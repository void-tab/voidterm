//! Install layout, discovery, approvals state, and safe package copying.
//!
//! Installed packages live under the XDG config directory; plugin data, tool downloads, and logs
//! live under the XDG data directory. Project-local packages live under `.voidterm/plugins/` and
//! override a global package with the same id for that project.
//!
//! The module also resolves the XDG base directories and re-exports the owner-only filesystem
//! helpers, so the host and the app write private files the same way.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    capability::{Capabilities, CapabilityGrant},
    manifest::{ManifestError, PluginId, PluginManifest},
};

/// The owner-only filesystem helpers, re-exported so that every crate that writes a private
/// file creates it the same way.
pub use crate::fsutil::{open_append_private, private_dir, set_mode, write_atomic_private};

/// Maximum files in one plugin package.
pub const MAX_PACKAGE_FILES: usize = 10_000;
/// Maximum total bytes in one plugin package.
pub const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;

/// `$XDG_CONFIG_HOME/voidterm`.
pub fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config").join("voidterm")
}

/// `$XDG_DATA_HOME/voidterm`.
pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share").join("voidterm")
}

/// Global installed plugins.
pub fn plugins_dir() -> PathBuf {
    config_dir().join("plugins")
}

/// Project-local installed plugins.
pub fn project_plugins_dir(project: &Path) -> PathBuf {
    project.join(".voidterm").join("plugins")
}

/// Per-plugin data directory.
pub fn plugin_data_dir(id: &PluginId) -> PathBuf {
    data_dir().join("plugins").join(id.as_str())
}

/// Verified tool cache: `tools/<sha256>/<name>`.
pub fn tool_cache_dir() -> PathBuf {
    data_dir().join("tools")
}

/// Per-plugin log directory.
pub fn logs_dir() -> PathBuf {
    data_dir().join("logs").join("plugins")
}

/// Enablement and approval state: `config/plugins.toml`.
pub fn state_path() -> PathBuf {
    config_dir().join("plugins.toml")
}

/// The base directory the XDG variable `variable` names.
///
/// An empty variable counts as unset, so a blank `XDG_CONFIG_HOME` falls back to the home
/// directory instead of resolving to the current directory.
pub fn xdg_dir(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}

/// The user's home directory, empty when the environment names none.
pub fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// One plugin's persisted state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginState {
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub enabled: bool,
    /// Fingerprint the user approved, from [`PluginManifest::fingerprint`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<String>,
    /// The capabilities the user granted, as a subset of the declared set.
    ///
    /// `None` marks an approval written before grants existed: it approved the whole
    /// declared set, which is what the host grants for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted: Option<CapabilityGrant>,
    /// The fingerprint that binds the approved package to the granted set.
    ///
    /// The grant is part of what the user approved, so it takes part in the approval
    /// fingerprint: a changed grant no longer matches and the host asks again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_fingerprint: Option<String>,
    /// Human-readable timestamp supplied by the caller that recorded approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// Where the package came from, for the approval dialog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
}

/// `config/plugins.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginStateFile {
    #[serde(default)]
    pub plugins: BTreeMap<String, PluginState>,
}

/// A discovered package and its state.
#[derive(Clone, Debug)]
pub struct InstalledPlugin {
    pub id: PluginId,
    pub dir: PathBuf,
    pub manifest: PluginManifest,
    pub state: PluginState,
    pub project_local: bool,
    /// Key in `plugins.toml`: the id for global packages, `id@<project>` for project-local ones.
    pub state_key: String,
    /// The package's fingerprint, computed when it was discovered.
    ///
    /// Hashing the package is not cheap, so discovery does it once and every reader uses
    /// this value.
    pub fingerprint: Option<String>,
}

impl InstalledPlugin {
    /// Does the recorded approval match the current package bytes?
    pub fn approved_fingerprint(&self) -> Option<&str> {
        self.state.approved.as_deref()
    }

    /// The package fingerprint, computed when the package was discovered.
    ///
    /// A package whose fingerprint cannot be computed (a symlink, an unreadable file) has
    /// none, and is never approved.
    pub fn fingerprint(&self) -> Option<&str> {
        self.fingerprint.as_deref()
    }

    /// The capabilities the plugin may use: the declared set narrowed by the user's grant.
    ///
    /// An approval written before grants existed stored no grant and approved the whole
    /// declared set, which is what the host grants for it.
    pub fn granted_capabilities(&self) -> Capabilities {
        match &self.state.granted {
            Some(grant) => self.manifest.capabilities.granted(grant),
            None => self.manifest.capabilities.clone(),
        }
    }

    /// Is the package approved for exactly these bytes and this grant?
    pub fn is_approved(&self) -> bool {
        let Some(current) = self.fingerprint() else {
            return false;
        };
        let Some(approved) = self.state.approved.as_deref() else {
            return false;
        };
        if approved != current {
            return false;
        }
        match (&self.state.granted, &self.state.grant_fingerprint) {
            // An approval written before grants existed covers the whole declared set.
            (None, None) => true,
            (Some(grant), Some(recorded)) => {
                let granted = self.manifest.capabilities.granted(grant);
                recorded == &approval_fingerprint(current, &granted)
            }
            // A grant without the fingerprint that binds it is no approval.
            _ => false,
        }
    }
}

/// The approval fingerprint of a package and the capabilities it was granted.
///
/// The package fingerprint covers the bytes; this mixes in the granted set, so a changed
/// grant no longer matches the recorded approval and the host asks the user again.
pub fn approval_fingerprint(package_fingerprint: &str, granted: &Capabilities) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"voidterm-plugin-grant-v1\0");
    bytes.extend_from_slice(package_fingerprint.as_bytes());
    bytes.push(0);
    for capability in granted.requested() {
        bytes.extend_from_slice(capability.id().as_bytes());
        bytes.push(0);
    }
    format!("sha256:{}", crate::hash::sha256_bytes(&bytes))
}

/// One package that could not be loaded.
#[derive(Clone, Debug)]
pub struct DiscoveryProblem {
    pub path: PathBuf,
    pub error: String,
}

/// All discovered packages plus per-package problems.
#[derive(Clone, Debug, Default)]
pub struct Discovery {
    pub plugins: Vec<InstalledPlugin>,
    pub problems: Vec<DiscoveryProblem>,
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("`{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("plugin `{0}` is already installed")]
    AlreadyInstalled(String),
    #[error("`{0}` is not a plugin directory")]
    NotADirectory(PathBuf),
    #[error("plugin package contains a symlink: `{0}`")]
    Symlink(PathBuf),
    #[error("plugin package contains an unsupported file: `{0}`")]
    UnsupportedFile(PathBuf),
    #[error("plugin package exceeds {MAX_PACKAGE_FILES} files")]
    TooManyFiles,
    #[error("plugin package exceeds {MAX_PACKAGE_BYTES} bytes")]
    TooLarge,
    #[error("plugin `{0}` is not installed")]
    NotInstalled(String),
    #[error("the grant names a capability the plugin did not declare: {0}")]
    GrantNotDeclared(String),
    #[error("invalid plugins.toml: {0}")]
    State(#[from] toml::de::Error),
}

/// Discover global and project-local packages using the default paths.
pub fn discover(project: Option<&Path>) -> Discovery {
    let state = match load_state() {
        Ok(state) => state,
        Err(error) => {
            tracing::error!(%error, "plugins: could not read plugins.toml; using defaults");
            PluginStateFile::default()
        }
    };
    let project_dir = project.map(project_plugins_dir);
    discover_in(&plugins_dir(), project_dir.as_deref(), &state)
}

/// Discover packages in explicit directories. Project-local packages override globals by id.
pub fn discover_in(global: &Path, project: Option<&Path>, state: &PluginStateFile) -> Discovery {
    let mut plugins = BTreeMap::<String, InstalledPlugin>::new();
    let mut problems = Vec::new();
    scan_dir(global, false, None, state, &mut plugins, &mut problems);
    if let Some(project) = project {
        scan_dir(
            project,
            true,
            project.parent().and_then(Path::parent),
            state,
            &mut plugins,
            &mut problems,
        );
    }
    // Plugin ids are command namespaces. Two ids where one is a dot-prefix of the
    // other (for example `dev.acme` and `dev.acme.tool`) would let the shorter id claim
    // commands inside the longer plugin's namespace. Reject the shorter prefix plugin so
    // namespaces stay unambiguous.
    let ids: Vec<String> = plugins.keys().cloned().collect();
    let mut overlapping = Vec::new();
    for id in &ids {
        let prefix = format!("{id}.");
        if ids
            .iter()
            .any(|other| other != id && other.starts_with(&prefix))
        {
            overlapping.push(id.clone());
        }
    }
    for id in overlapping {
        if let Some(plugin) = plugins.remove(&id) {
            problems.push(DiscoveryProblem {
                path: plugin.dir,
                error: format!(
                    "plugin id `{id}` overlaps another installed plugin's id; rename one of them"
                ),
            });
        }
    }
    Discovery {
        plugins: plugins.into_values().collect(),
        problems,
    }
}

fn scan_dir(
    root: &Path,
    project_local: bool,
    project_root: Option<&Path>,
    state: &PluginStateFile,
    plugins: &mut BTreeMap<String, InstalledPlugin>,
    problems: &mut Vec<DiscoveryProblem>,
) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            problems.push(DiscoveryProblem {
                path: root.to_path_buf(),
                error: error.to_string(),
            });
            return;
        }
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() || !dir.join("plugin.toml").is_file() {
            continue;
        }
        match PluginManifest::load(&dir) {
            Ok(manifest) => {
                let key = state_key(manifest.id.as_str(), project_local, project_root);
                let plugin_state = state.plugins.get(&key).cloned().unwrap_or_default();
                let id = manifest.id.clone();
                let fingerprint = manifest.fingerprint(&dir).ok();
                plugins.insert(
                    id.as_str().to_owned(),
                    InstalledPlugin {
                        id,
                        dir,
                        manifest,
                        state: plugin_state,
                        project_local,
                        state_key: key,
                        fingerprint,
                    },
                );
            }
            Err(error) => problems.push(DiscoveryProblem {
                path: dir,
                error: error.to_string(),
            }),
        }
    }
}

fn state_key(id: &str, project_local: bool, project_root: Option<&Path>) -> String {
    if project_local {
        let root = project_root
            .map(|root| root.display().to_string())
            .unwrap_or_else(|| "project".to_owned());
        format!("{id}@{root}")
    } else {
        id.to_owned()
    }
}

/// Read the default state file, or an empty state when it does not exist.
pub fn load_state() -> Result<PluginStateFile, InstallError> {
    load_state_from(&state_path())
}

/// Read a state file from an explicit path.
pub fn load_state_from(path: &Path) -> Result<PluginStateFile, InstallError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(toml::from_str(&text)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(PluginStateFile::default()),
        Err(source) => Err(InstallError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Write the default state file atomically.
pub fn save_state(state: &PluginStateFile) -> Result<(), InstallError> {
    save_state_to(&state_path(), state)
}

/// Write a state file atomically to an explicit path.
pub fn save_state_to(path: &Path, state: &PluginStateFile) -> Result<(), InstallError> {
    let text = toml::to_string_pretty(state).map_err(|error| InstallError::Io {
        path: path.to_path_buf(),
        source: io::Error::other(error),
    })?;
    write_atomic_private(path, text.as_bytes()).map_err(|source| InstallError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Install a package from `source` into the default global directory.
pub fn install_global(source: &Path) -> Result<InstalledPlugin, InstallError> {
    let plugin = install_from_dir(source, &plugins_dir())?;
    let mut state = load_state()?;
    state.plugins.insert(
        plugin.id.as_str().to_owned(),
        PluginState {
            enabled: false,
            approved: None,
            granted: None,
            grant_fingerprint: None,
            approved_at: None,
            source: Some(
                source
                    .canonicalize()
                    .unwrap_or_else(|_| source.to_path_buf()),
            ),
        },
    );
    save_state(&state)?;
    Ok(plugin)
}

/// Copy a validated package into `dest_root/<id>` atomically.
pub fn install_from_dir(source: &Path, dest_root: &Path) -> Result<InstalledPlugin, InstallError> {
    let source = source
        .canonicalize()
        .map_err(|source_error| InstallError::Io {
            path: source.to_path_buf(),
            source: source_error,
        })?;
    if !source.is_dir() || !source.join("plugin.toml").is_file() {
        return Err(InstallError::NotADirectory(source));
    }
    let manifest = PluginManifest::load(&source)?;
    let dest = dest_root.join(manifest.id.as_str());
    if dest.exists() {
        return Err(InstallError::AlreadyInstalled(manifest.id.to_string()));
    }
    fs::create_dir_all(dest_root).map_err(|source| InstallError::Io {
        path: dest_root.to_path_buf(),
        source,
    })?;
    let temporary = dest_root.join(format!(
        ".{}.tmp-{}",
        manifest.id.as_str(),
        std::process::id()
    ));
    if temporary.exists() {
        fs::remove_dir_all(&temporary).map_err(|source| InstallError::Io {
            path: temporary.clone(),
            source,
        })?;
    }
    let copied = copy_dir(&source, &temporary);
    if let Err(error) = copied {
        let _ = fs::remove_dir_all(&temporary);
        return Err(error);
    }
    if let Err(source) = fs::rename(&temporary, &dest) {
        let _ = fs::remove_dir_all(&temporary);
        return Err(InstallError::Io {
            path: dest.clone(),
            source,
        });
    }
    // Re-read from the destination: verifies the copy and resolves the entry there.
    let manifest = match PluginManifest::load(&dest) {
        Ok(manifest) => manifest,
        Err(error) => {
            let _ = fs::remove_dir_all(&dest);
            return Err(InstallError::Manifest(error));
        }
    };
    let state_key = manifest.id.as_str().to_owned();
    let fingerprint = manifest.fingerprint(&dest).ok();
    Ok(InstalledPlugin {
        id: manifest.id.clone(),
        dir: dest,
        manifest,
        state: PluginState::default(),
        project_local: false,
        state_key,
        fingerprint,
    })
}

/// Remove an installed global plugin. Data is kept unless `purge_data` is set.
pub fn remove_global(id: &PluginId, purge_data: bool) -> Result<(), InstallError> {
    let dir = plugins_dir().join(id.as_str());
    if !dir.is_dir() {
        return Err(InstallError::NotInstalled(id.to_string()));
    }
    fs::remove_dir_all(&dir).map_err(|source| InstallError::Io { path: dir, source })?;
    let mut state = load_state()?;
    state.plugins.remove(id.as_str());
    save_state(&state)?;
    if purge_data {
        let data = plugin_data_dir(id);
        if data.is_dir() {
            fs::remove_dir_all(&data).map_err(|source| InstallError::Io { path: data, source })?;
        }
    }
    Ok(())
}

/// Record approval in memory. The caller saves the state (for example with
/// [`save_state`]); tests use this without touching the user's config.
///
/// The whole declared capability set is granted.
pub fn approve(
    state: &mut PluginStateFile,
    plugin: &InstalledPlugin,
    approved_at: impl Into<String>,
) -> Result<(), InstallError> {
    let grant = CapabilityGrant::all(&plugin.manifest.capabilities);
    approve_with_grants(state, plugin, &grant, approved_at)
}

/// Record approval for a granted subset of the declared capabilities.
///
/// The grant is narrowed to the declared set: a plugin is never granted a capability it
/// did not declare. The approval fingerprint covers the grant, so a grant that changes
/// later no longer matches the approval and the host asks the user again.
pub fn approve_with_grants(
    state: &mut PluginStateFile,
    plugin: &InstalledPlugin,
    grant: &CapabilityGrant,
    approved_at: impl Into<String>,
) -> Result<(), InstallError> {
    let fingerprint = plugin.fingerprint.clone().ok_or_else(|| {
        InstallError::Manifest(ManifestError::Fingerprint(std::io::Error::other(
            "the package could not be hashed",
        )))
    })?;
    let declared = &plugin.manifest.capabilities;
    if !declared.allows_all(grant.capabilities()) {
        return Err(InstallError::GrantNotDeclared(grant.ids().join(", ")));
    }
    let granted = declared.granted(grant);
    state.plugins.insert(
        plugin.state_key.clone(),
        PluginState {
            enabled: true,
            approved: Some(fingerprint.clone()),
            granted: Some(CapabilityGrant::new(granted.requested())),
            grant_fingerprint: Some(approval_fingerprint(&fingerprint, &granted)),
            approved_at: Some(approved_at.into()),
            source: plugin.state.source.clone(),
        },
    );
    Ok(())
}

fn copy_dir(source: &Path, dest: &Path) -> Result<(), InstallError> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    fs::create_dir_all(dest).map_err(|source| InstallError::Io {
        path: dest.to_path_buf(),
        source,
    })?;
    copy_children(source, dest, &mut files, &mut bytes)?;
    Ok(())
}

fn copy_children(
    source: &Path,
    dest: &Path,
    files: &mut usize,
    bytes: &mut u64,
) -> Result<(), InstallError> {
    let entries = fs::read_dir(source).map_err(|source_error| InstallError::Io {
        path: source.to_path_buf(),
        source: source_error,
    })?;
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let from = entry.path();
        let to = dest.join(entry.file_name());
        let metadata = fs::symlink_metadata(&from).map_err(|source| InstallError::Io {
            path: from.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() {
            return Err(InstallError::Symlink(from));
        }
        if metadata.is_dir() {
            fs::create_dir_all(&to).map_err(|source| InstallError::Io {
                path: to.clone(),
                source,
            })?;
            copy_children(&from, &to, files, bytes)?;
        } else if metadata.is_file() {
            *files += 1;
            if *files > MAX_PACKAGE_FILES {
                return Err(InstallError::TooManyFiles);
            }
            *bytes = bytes.saturating_add(metadata.len());
            if *bytes > MAX_PACKAGE_BYTES {
                return Err(InstallError::TooLarge);
            }
            fs::copy(&from, &to).map_err(|source| InstallError::Io {
                path: to.clone(),
                source,
            })?;
        } else {
            return Err(InstallError::UnsupportedFile(from));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::Capability;
    use std::fs;

    const MANIFEST: &str = r#"
schema = 1
id = "dev.example.hello"
name = "Hello"
version = "0.1.0"
api = 1
entry = "bin/hello"
"#;

    const CAPABILITIES_MANIFEST: &str = r#"
schema = 1
id = "dev.example.tools"
name = "Tools"
version = "0.1.0"
api = 1
entry = "bin/hello"

[capabilities]
process = true
listeners = true
"#;

    fn package(dir: &Path) {
        fs::create_dir_all(dir.join("bin")).expect("bin");
        fs::write(dir.join("plugin.toml"), MANIFEST).expect("manifest");
        fs::write(dir.join("bin/hello"), b"#!/bin/sh\n").expect("entry");
    }

    fn package_with_capabilities(dir: &Path) {
        fs::create_dir_all(dir.join("bin")).expect("bin");
        fs::write(dir.join("plugin.toml"), CAPABILITIES_MANIFEST).expect("manifest");
        fs::write(dir.join("bin/hello"), b"#!/bin/sh\n").expect("entry");
    }

    #[test]
    fn installs_and_discovers_without_activation() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");
        assert_eq!(plugin.id.as_str(), "dev.example.hello");
        assert!(plugin.dir.join("bin/hello").is_file());
        assert!(!plugin.state.enabled);

        let discovery = discover_in(&dest, None, &PluginStateFile::default());
        assert_eq!(discovery.plugins.len(), 1);
        assert!(discovery.problems.is_empty());
        assert!(!discovery.plugins[0].is_approved());
    }

    #[test]
    fn overlapping_dotted_plugin_ids_are_rejected() {
        let root = tempfile::tempdir().expect("tempdir");
        let global = root.path().join("global");
        let shorter = global.join("dev.example");
        let longer = global.join("dev.example.tool");
        for (dir, id) in [(&shorter, "dev.example"), (&longer, "dev.example.tool")] {
            fs::create_dir_all(dir.join("bin")).expect("bin");
            fs::write(
                dir.join("plugin.toml"),
                MANIFEST.replace("dev.example.hello", id),
            )
            .expect("manifest");
            fs::write(dir.join("bin/hello"), b"#!/bin/sh\n").expect("entry");
        }
        let discovery = discover_in(&global, None, &PluginStateFile::default());
        assert_eq!(discovery.plugins.len(), 1);
        assert_eq!(discovery.plugins[0].id.as_str(), "dev.example.tool");
        assert!(
            discovery
                .problems
                .iter()
                .any(|problem| problem.error.contains("overlaps")),
            "the overlapping id was not reported: {:?}",
            discovery.problems
        );
    }

    #[test]
    fn rejects_a_second_install() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package(&source);
        let dest = root.path().join("installed");
        install_from_dir(&source, &dest).expect("install");
        assert!(matches!(
            install_from_dir(&source, &dest),
            Err(InstallError::AlreadyInstalled(_))
        ));
    }

    #[test]
    fn project_packages_override_globals() {
        let root = tempfile::tempdir().expect("tempdir");
        let global = root.path().join("global");
        let project = root.path().join("project/.voidterm/plugins");
        let source = root.path().join("source");
        package(&source);
        install_from_dir(&source, &global).expect("global");
        install_from_dir(&source, &project).expect("project");
        let discovery = discover_in(&global, Some(&project), &PluginStateFile::default());
        assert_eq!(discovery.plugins.len(), 1);
        assert!(discovery.plugins[0].project_local);
    }

    #[test]
    fn state_round_trips_and_approval_is_fingerprint_bound() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");
        let mut state = PluginStateFile::default();
        state.plugins.insert(
            plugin.id.as_str().to_owned(),
            PluginState {
                enabled: true,
                approved: None,
                granted: None,
                grant_fingerprint: None,
                approved_at: None,
                source: None,
            },
        );
        let state_file = root.path().join("plugins.toml");
        save_state_to(&state_file, &state).expect("save");
        assert_eq!(load_state_from(&state_file).expect("load"), state);
        assert!(
            fs::read_dir(root.path())
                .expect("read_dir")
                .all(|entry| !entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".tmp")),
            "atomic state write left a temporary file"
        );

        let mut plugin = plugin;
        plugin.state = state.plugins[plugin.id.as_str()].clone();
        assert!(!plugin.is_approved());
        approve(&mut state, &plugin, "2026-12-11T18:00:00Z").expect("approve");
        plugin.state = state.plugins[plugin.id.as_str()].clone();
        assert!(plugin.is_approved());
        fs::write(plugin.dir.join("bin/hello"), b"#!/bin/sh\necho changed\n").expect("change");
        // The fingerprint is computed when the package is discovered, so the change shows
        // up on the next discovery — which is what the host does before it starts a plugin.
        let changed = discover_in(&dest, None, &state)
            .plugins
            .into_iter()
            .find(|found| found.id == plugin.id)
            .expect("discovered");
        assert!(!changed.is_approved());
    }

    #[test]
    fn a_change_anywhere_in_the_package_invalidates_the_approval() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package(&source);
        // A helper the entry loads at run time.
        fs::write(source.join("helper.sh"), b"echo helper\n").expect("helper");
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");

        let mut state = PluginStateFile::default();
        approve(&mut state, &plugin, "2026-12-11T18:00:00Z").expect("approve");
        let mut plugin = plugin;
        plugin.state = state.plugins[plugin.id.as_str()].clone();
        assert!(plugin.is_approved());

        // The entry did not change; a file it loads did.
        fs::write(source.join("helper.sh"), b"echo changed\n").expect("change helper");
        let changed = install_from_dir(&source, &dest);
        assert!(
            changed.is_err(),
            "the package is already installed, so the change is invisible"
        );

        // The same change inside the installed package invalidates the approval.
        fs::write(plugin.dir.join("helper.sh"), b"echo changed\n").expect("change helper");
        let redone = discover_in(&dest, None, &state)
            .plugins
            .into_iter()
            .find(|found| found.id == plugin.id)
            .expect("discovered");
        assert!(
            !redone.is_approved(),
            "a helper change must invalidate the approval"
        );
    }

    #[test]
    fn project_approval_uses_the_project_qualified_key() {
        let root = tempfile::tempdir().expect("tempdir");
        let global = root.path().join("global");
        let project = root.path().join("project/.voidterm/plugins");
        let source = root.path().join("source");
        package(&source);
        install_from_dir(&source, &global).expect("global");
        install_from_dir(&source, &project).expect("project");
        let discovery = discover_in(&global, Some(&project), &PluginStateFile::default());
        let plugin = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.project_local)
            .expect("project plugin");
        assert!(plugin.state_key.starts_with("dev.example.hello@"));
        let mut state = PluginStateFile::default();
        approve(&mut state, plugin, "2026-12-11T18:00:00Z").expect("approve");
        assert!(state.plugins.contains_key(&plugin.state_key));
    }

    #[test]
    fn rejects_symlinks_in_a_package() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package(&source);
        let outside = root.path().join("outside");
        fs::write(&outside, b"x").expect("outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, source.join("bin/link")).expect("symlink");
        let dest = root.path().join("installed");
        assert!(matches!(
            install_from_dir(&source, &dest),
            Err(InstallError::Symlink(_))
        ));
        assert!(!dest.join("dev.example.hello").exists());
    }

    #[test]
    fn the_granted_set_round_trips_and_narrows_the_plugin() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package_with_capabilities(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");

        let at = "2026-12-11T18:00:00Z";
        let grant = CapabilityGrant::new([Capability::Listeners]);
        let mut state = PluginStateFile::default();
        approve_with_grants(&mut state, &plugin, &grant, at).expect("approve");

        let state_file = root.path().join("plugins.toml");
        save_state_to(&state_file, &state).expect("save");
        let loaded = load_state_from(&state_file).expect("load");
        let stored = loaded.plugins[plugin.id.as_str()].clone();
        assert_eq!(
            stored.granted.as_ref().map(CapabilityGrant::ids),
            Some(vec!["listeners"])
        );

        let mut plugin = plugin;
        plugin.state = stored;
        assert!(plugin.is_approved());
        let granted = plugin.granted_capabilities();
        assert!(granted.allows(Capability::Listeners));
        assert!(!granted.allows(Capability::Process));
    }

    #[test]
    fn an_approval_without_a_grant_keeps_the_declared_capabilities() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package_with_capabilities(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");

        // An approval written before grants existed: the package fingerprint, no grant.
        let mut state = PluginStateFile::default();
        state.plugins.insert(
            plugin.id.as_str().to_owned(),
            PluginState {
                enabled: true,
                approved: plugin.fingerprint.clone(),
                granted: None,
                grant_fingerprint: None,
                approved_at: Some("2026-12-11T18:00:00Z".to_owned()),
                source: None,
            },
        );
        let mut plugin = plugin;
        plugin.state = state.plugins[plugin.id.as_str()].clone();
        assert!(plugin.is_approved());
        let granted = plugin.granted_capabilities();
        assert!(granted.allows(Capability::Process));
        assert!(granted.allows(Capability::Listeners));
    }

    #[test]
    fn a_changed_grant_invalidates_the_approval() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package_with_capabilities(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");

        let at = "2026-12-11T18:00:00Z";
        let grant = CapabilityGrant::new([Capability::Listeners]);
        let mut state = PluginStateFile::default();
        approve_with_grants(&mut state, &plugin, &grant, at).expect("approve");

        // The grant in the state file no longer matches the one the approval covers.
        let stored = state.plugins.get_mut(plugin.id.as_str()).expect("state");
        stored.granted = Some(CapabilityGrant::new([Capability::Process]));
        let mut plugin = plugin;
        plugin.state = stored.clone();
        assert!(!plugin.is_approved());
    }

    #[test]
    fn a_grant_cannot_name_an_undeclared_capability() {
        let root = tempfile::tempdir().expect("tempdir");
        let source = root.path().join("source");
        package_with_capabilities(&source);
        let dest = root.path().join("installed");
        let plugin = install_from_dir(&source, &dest).expect("install");

        let grant = CapabilityGrant::new([Capability::Listeners, Capability::Clipboard]);
        let mut state = PluginStateFile::default();
        assert!(matches!(
            approve_with_grants(&mut state, &plugin, &grant, "2026-12-11T18:00:00Z"),
            Err(InstallError::GrantNotDeclared(_))
        ));
        assert!(state.plugins.is_empty());
    }
}
