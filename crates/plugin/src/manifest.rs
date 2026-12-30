//! `plugin.toml`: identity, entry point, capabilities, declared tools, and approval fingerprint.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt, fs, io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::Digest as _;

use crate::{
    API_VERSION, MANIFEST_SCHEMA,
    capability::{Capabilities, ScopeContext, ScopeError, expand_scope},
    hash::{is_sha256, sha256_bytes},
};

/// Tool downloads are capped; a plugin cannot declare a multi-gigabyte payload by accident.
pub const MAX_TOOL_BYTES: u64 = 512 * 1024 * 1024;

/// A plugin identifier: lowercase, path-safe, used as a namespace and directory name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginId(String);

#[derive(Clone, Debug, thiserror::Error)]
pub enum IdError {
    #[error("must not be empty")]
    Empty,
    #[error("must be at most 64 characters")]
    TooLong,
    #[error("must start with a lowercase letter or digit")]
    Start,
    #[error("contains invalid character `{0}`")]
    Char(char),
    #[error("must not contain `..`")]
    Parent,
}

impl PluginId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        let value = value.into();
        if value.is_empty() {
            return Err(IdError::Empty);
        }
        if value.len() > 64 {
            return Err(IdError::TooLong);
        }
        if value.contains("..") {
            return Err(IdError::Parent);
        }
        let mut chars = value.chars();
        let first = chars.next().ok_or(IdError::Empty)?;
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(IdError::Start);
        }
        for character in value.chars() {
            if !(character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '.' | '_' | '-'))
            {
                return Err(IdError::Char(character));
            }
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for PluginId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Serialize for PluginId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// When the host may start the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activation {
    Startup,
    ProjectOpen,
    Command(String),
}

impl fmt::Display for Activation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Startup => formatter.write_str("startup"),
            Self::ProjectOpen => formatter.write_str("project-open"),
            Self::Command(id) => write!(formatter, "command:{id}"),
        }
    }
}

impl Serialize for Activation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Activation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "startup" => Ok(Self::Startup),
            "project-open" => Ok(Self::ProjectOpen),
            _ => value
                .strip_prefix("command:")
                .filter(|id| !id.is_empty())
                .map(|id| Self::Command(id.to_owned()))
                .ok_or_else(|| serde::de::Error::custom(format!("invalid activation `{value}`"))),
        }
    }
}

/// `entry = { command = ["python3", "main.py"] }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandEntry {
    pub command: Vec<String>,
}

/// A path relative to the plugin directory, or an explicit command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Entrypoint {
    Path(PathBuf),
    Command(CommandEntry),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolPlatform {
    Linux,
    Windows,
    Macos,
    Any,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Binary,
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    Gzip,
    Zip,
    Xz,
    Zstd,
}

/// Post-download handling. The host never executes a tool during install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolInstall {
    /// Octal mode string, for example `"0755"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chmod: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decompress: Option<Compression>,
}

/// One manifest-declared download. The approval fingerprint covers every field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolSpec {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub platform: ToolPlatform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    pub kind: ToolKind,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<ToolInstall>,
}

/// The parsed `plugin.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub schema: u32,
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub api: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    pub entry: Entrypoint,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activation: Vec<Activation>,
    #[serde(default, skip_serializing_if = "Capabilities::is_empty")]
    pub capabilities: Capabilities,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
}

impl Capabilities {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("`{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid plugin.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("unsupported manifest schema {0}; expected {MANIFEST_SCHEMA}")]
    UnsupportedSchema(u32),
    #[error("plugin targets API {plugin}; this host supports API {host}")]
    UnsupportedApi { plugin: u32, host: u32 },
    #[error("invalid plugin id: {0}")]
    Id(#[from] IdError),
    #[error("plugin name is empty")]
    EmptyName,
    #[error("plugin version is empty")]
    EmptyVersion,
    #[error("entry `{0}` must be a relative path inside the plugin directory")]
    InvalidEntry(PathBuf),
    #[error("entry `{0}` does not exist or is not a file")]
    EntryMissing(PathBuf),
    #[error("entry `{0}` is a symlink")]
    EntrySymlink(PathBuf),
    #[error("entry command is empty")]
    EmptyCommand,
    #[error("invalid tool id `{0}`")]
    InvalidToolId(String),
    #[error("tool `{0}` name is empty")]
    EmptyToolName(String),
    #[error("tool `{id}` has an unsafe name `{name}`")]
    UnsafeToolName { id: String, name: String },
    #[error("duplicate tool id `{0}`")]
    DuplicateTool(String),
    #[error("tool `{id}` url must be https: `{url}`")]
    InvalidToolUrl { id: String, url: String },
    #[error("tool `{0}` sha256 must be 64 hex characters")]
    InvalidToolSha(String),
    #[error("tool `{id}` size {size} is outside 1..={max}")]
    InvalidToolSize { id: String, size: u64, max: u64 },
    #[error("tool `{id}` chmod `{chmod}` is not an octal mode")]
    InvalidChmod { id: String, chmod: String },
    #[error("invalid environment key `{0}`")]
    InvalidEnvKey(String),
    #[error("activation `{0}` must target a command in this plugin's namespace")]
    InvalidActivation(String),
    #[error("invalid event name in capabilities")]
    InvalidEvent,
    #[error("invalid filesystem scope: {0}")]
    Scope(#[from] ScopeError),
    #[error("could not fingerprint the plugin: {0}")]
    Fingerprint(io::Error),
    #[error("plugin package contains a symlink: `{0}`")]
    PackageSymlink(PathBuf),
}

impl PluginManifest {
    /// Parse and validate a manifest from text.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(text)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Read `plugin.toml` from `dir`, validate it, and verify its entry point.
    pub fn load(dir: &Path) -> Result<Self, ManifestError> {
        let path = dir.join("plugin.toml");
        let text = fs::read_to_string(&path).map_err(|source| ManifestError::Io {
            path: path.clone(),
            source,
        })?;
        let manifest = Self::parse(&text)?;
        manifest.validate_in_dir(dir)?;
        Ok(manifest)
    }

    /// Validate fields that do not need the plugin directory.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ManifestError::UnsupportedSchema(self.schema));
        }
        if self.api == 0 || self.api > API_VERSION {
            return Err(ManifestError::UnsupportedApi {
                plugin: self.api,
                host: API_VERSION,
            });
        }
        if self.name.trim().is_empty() {
            return Err(ManifestError::EmptyName);
        }
        if self.version.trim().is_empty() {
            return Err(ManifestError::EmptyVersion);
        }
        match &self.entry {
            Entrypoint::Path(path) => Self::validate_entry_path(path)?,
            Entrypoint::Command(command) => {
                if command.command.is_empty() || command.command[0].trim().is_empty() {
                    return Err(ManifestError::EmptyCommand);
                }
                if command.command.iter().any(|part| part.contains('\0')) {
                    return Err(ManifestError::EmptyCommand);
                }
            }
        }
        for (key, value) in &self.env {
            if key.trim().is_empty() || key.contains('=') || key.contains('\0') {
                return Err(ManifestError::InvalidEnvKey(key.clone()));
            }
            if value.contains('\0') {
                return Err(ManifestError::InvalidEnvKey(key.clone()));
            }
        }
        for activation in &self.activation {
            if let Activation::Command(id) = activation {
                let prefix = format!("{}.", self.id.as_str());
                if !id.starts_with(&prefix) {
                    return Err(ManifestError::InvalidActivation(id.clone()));
                }
            }
        }
        for event in &self.capabilities.events {
            if event.trim().is_empty() || event.contains(char::is_whitespace) {
                return Err(ManifestError::InvalidEvent);
            }
        }
        self.validate_scopes()?;
        self.validate_tools()?;
        Ok(())
    }

    /// Validate that the entry point exists inside the plugin directory and is not a symlink.
    pub fn validate_in_dir(&self, dir: &Path) -> Result<(), ManifestError> {
        self.validate()?;
        let Entrypoint::Path(entry) = &self.entry else {
            return Ok(());
        };
        let full = dir.join(entry);
        let metadata = match fs::symlink_metadata(&full) {
            Ok(metadata) => metadata,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Err(ManifestError::EntryMissing(entry.clone()));
            }
            Err(source) => {
                return Err(ManifestError::Io {
                    path: full.clone(),
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() {
            return Err(ManifestError::EntrySymlink(entry.clone()));
        }
        if !metadata.is_file() {
            return Err(ManifestError::EntryMissing(entry.clone()));
        }
        let dir = dir.canonicalize().map_err(|source| ManifestError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let entry = full.canonicalize().map_err(|source| ManifestError::Io {
            path: full.clone(),
            source,
        })?;
        if !entry.starts_with(&dir) {
            return Err(ManifestError::InvalidEntry(full));
        }
        Ok(())
    }

    /// The resolved entry executable, when the manifest uses a path.
    pub fn entry_path(&self, dir: &Path) -> Option<PathBuf> {
        match &self.entry {
            Entrypoint::Path(path) => Some(dir.join(path)),
            Entrypoint::Command(_) => None,
        }
    }

    /// The full command line: entry plus declared arguments.
    pub fn command(&self, dir: &Path) -> Vec<OsString> {
        let mut command: Vec<OsString> = match &self.entry {
            Entrypoint::Path(path) => vec![dir.join(path).into_os_string()],
            Entrypoint::Command(entry) => entry.command.iter().map(OsString::from).collect(),
        };
        command.extend(self.args.iter().map(OsString::from));
        command
    }

    /// A stable fingerprint of the whole package.
    ///
    /// Every file the package ships is hashed, by relative path and content, so a change
    /// anywhere in it — a helper module the entry imports, a bundled tool, a comment in the
    /// manifest — invalidates the approval. The point is to approve exactly what runs.
    ///
    /// Files are streamed, so a large package is hashed without being held in memory.
    pub fn fingerprint(&self, dir: &Path) -> Result<String, ManifestError> {
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"voidterm-plugin-v2\0");
        let mut files = Vec::new();
        collect_files(dir, dir, &mut files)?;
        files.sort();
        for relative in &files {
            hasher.update(b"\0file\0");
            hasher.update(relative.to_string_lossy().as_bytes());
            hasher.update(b"\0");
            let path = dir.join(relative);
            let mut file = fs::File::open(&path).map_err(|source| ManifestError::Io {
                path: path.clone(),
                source,
            })?;
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let read = std::io::Read::read(&mut file, &mut buffer).map_err(|source| {
                    ManifestError::Io {
                        path: path.clone(),
                        source,
                    }
                })?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
        }
        Ok(format!("sha256:{}", crate::hash::hex(&hasher.finalize())))
    }

    fn validate_entry_path(path: &Path) -> Result<(), ManifestError> {
        if path.as_os_str().is_empty() || path.is_absolute() {
            return Err(ManifestError::InvalidEntry(path.to_path_buf()));
        }
        for component in path.components() {
            if matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            ) {
                return Err(ManifestError::InvalidEntry(path.to_path_buf()));
            }
        }
        Ok(())
    }

    fn validate_scopes(&self) -> Result<(), ManifestError> {
        let Some(filesystem) = &self.capabilities.filesystem else {
            return Ok(());
        };
        let context = ScopeContext {
            project: Some(PathBuf::from("/project")),
            plugin_dir: PathBuf::from("/plugin"),
            plugin_data: PathBuf::from("/data"),
            tools: PathBuf::from("/tools"),
            home: PathBuf::from("/home"),
        };
        for scope in filesystem.read.iter().chain(filesystem.write.iter()) {
            expand_scope(scope, &context)?;
        }
        Ok(())
    }

    fn validate_tools(&self) -> Result<(), ManifestError> {
        let mut seen = std::collections::BTreeSet::new();
        for tool in &self.tools {
            PluginId::new(tool.id.clone())
                .map_err(|_| ManifestError::InvalidToolId(tool.id.clone()))?;
            if tool.name.trim().is_empty() {
                return Err(ManifestError::EmptyToolName(tool.id.clone()));
            }
            if !valid_tool_name(&tool.name) {
                return Err(ManifestError::UnsafeToolName {
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                });
            }
            if !seen.insert(tool.id.as_str()) {
                return Err(ManifestError::DuplicateTool(tool.id.clone()));
            }
            if !tool.url.starts_with("https://")
                || tool.url.len() <= "https://".len()
                || tool.url.contains(char::is_whitespace)
            {
                return Err(ManifestError::InvalidToolUrl {
                    id: tool.id.clone(),
                    url: tool.url.clone(),
                });
            }
            if !is_sha256(&tool.sha256) {
                return Err(ManifestError::InvalidToolSha(tool.id.clone()));
            }
            if tool.size == 0 || tool.size > MAX_TOOL_BYTES {
                return Err(ManifestError::InvalidToolSize {
                    id: tool.id.clone(),
                    size: tool.size,
                    max: MAX_TOOL_BYTES,
                });
            }
            if let Some(install) = &tool.install
                && let Some(chmod) = &install.chmod
            {
                let digits = chmod.trim_start_matches("0o");
                if digits.is_empty()
                    || u32::from_str_radix(digits, 8).map_or(true, |mode| mode > 0o7777)
                {
                    return Err(ManifestError::InvalidChmod {
                        id: tool.id.clone(),
                        chmod: chmod.clone(),
                    });
                }
            }
            if let Some(arch) = &tool.arch
                && arch.trim().is_empty()
            {
                return Err(ManifestError::InvalidToolId(tool.id.clone()));
            }
        }
        Ok(())
    }
}

/// A tool name must be one plain path component below the verified cache entry.
fn valid_tool_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Collect the files of a package, relative to its root.
///
/// Symlinks are refused: a package that ships one can change its content after approval.
fn collect_files(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), ManifestError> {
    let entries = fs::read_dir(dir).map_err(|source| ManifestError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(|source| ManifestError::Io {
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() {
            return Err(ManifestError::PackageSymlink(path));
        }
        if metadata.is_dir() {
            collect_files(root, &path, files)?;
        } else if metadata.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| ManifestError::Io {
                    path: path.clone(),
                    source: io::Error::other(error),
                })?
                .to_path_buf();
            files.push(relative);
        }
    }
    Ok(())
}

/// Hash arbitrary bytes for callers that need a tool cache key.
pub fn sha256_of_bytes(bytes: &[u8]) -> String {
    sha256_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const MINIMAL: &str = r#"
schema = 1
id = "dev.example.hello"
name = "Hello"
version = "0.1.0"
api = 1
entry = "bin/hello"
"#;

    fn manifest_text() -> &'static str {
        r#"
schema = 1
id = "dev.voidterm.pentest"
name = "Pentest Toolkit"
version = "0.1.0"
api = 1
entry = "bin/pentest"
activation = ["startup"]

[capabilities]
terminal = ["read", "write", "subscribe"]
listeners = true
events = ["listener.accepted", "connection.closed"]

[capabilities.filesystem]
read = ["${project}", "${plugin.data}", "${tools}"]
write = ["${plugin.data}"]

[[tools]]
id = "chisel"
name = "chisel"
version = "1.10.1"
platform = "linux"
arch = "amd64"
kind = "binary"
url = "https://example.com/chisel"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
size = 1234
license = "MIT"
install = { chmod = "0755", decompress = "gzip" }
"#
    }

    fn write_plugin(dir: &Path, text: &str) {
        fs::write(dir.join("plugin.toml"), text).expect("manifest");
        fs::create_dir_all(dir.join("bin")).expect("bin");
        fs::write(dir.join("bin/hello"), b"#!/bin/sh\n").expect("entry");
        fs::write(dir.join("bin/pentest"), b"#!/bin/sh\n").expect("entry");
    }

    #[test]
    fn parses_a_minimal_manifest() {
        let manifest = PluginManifest::parse(MINIMAL).expect("parse");
        assert_eq!(manifest.id.as_str(), "dev.example.hello");
        assert_eq!(manifest.entry, Entrypoint::Path(PathBuf::from("bin/hello")));
        assert!(manifest.activation.is_empty());
        assert_eq!(manifest.capabilities, Capabilities::default());
    }

    #[test]
    fn parses_capabilities_tools_and_scopes() {
        let manifest = PluginManifest::parse(manifest_text()).expect("parse");
        assert!(manifest.capabilities.listeners);
        assert!(
            manifest
                .capabilities
                .allows(crate::Capability::TerminalRead)
        );
        assert_eq!(manifest.tools.len(), 1);
        assert_eq!(manifest.tools[0].id, "chisel");
        assert_eq!(
            manifest.tools[0].install.as_ref().unwrap().chmod.as_deref(),
            Some("0755")
        );
    }

    #[test]
    fn rejects_a_bad_id() {
        let text = MINIMAL.replace("dev.example.hello", "Bad/Id");
        assert!(PluginManifest::parse(&text).is_err());
    }

    #[test]
    fn rejects_unknown_schema_and_newer_api() {
        let schema = MINIMAL.replace("schema = 1", "schema = 2");
        assert!(matches!(
            PluginManifest::parse(&schema),
            Err(ManifestError::UnsupportedSchema(2))
        ));
        let api = MINIMAL.replace("api = 1", "api = 9");
        assert!(matches!(
            PluginManifest::parse(&api),
            Err(ManifestError::UnsupportedApi { plugin: 9, host: 1 })
        ));
    }

    #[test]
    fn rejects_escaping_entry() {
        let text = MINIMAL.replace("entry = \"bin/hello\"", "entry = \"../hello\"");
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidEntry(_))
        ));
    }

    #[test]
    fn validates_entry_inside_the_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(dir.path(), MINIMAL);
        let manifest = PluginManifest::load(dir.path()).expect("load");
        let entry = manifest.entry_path(dir.path()).expect("entry");
        assert!(entry.is_file());
        assert!(
            manifest
                .fingerprint(dir.path())
                .expect("fingerprint")
                .starts_with("sha256:")
        );
    }

    #[test]
    fn rejects_a_missing_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("plugin.toml"), MINIMAL).expect("manifest");
        assert!(matches!(
            PluginManifest::load(dir.path()),
            Err(ManifestError::EntryMissing(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlink_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside");
        fs::write(&outside, b"x").expect("outside");
        fs::create_dir_all(dir.path().join("bin")).expect("bin");
        std::os::unix::fs::symlink(&outside, dir.path().join("bin/hello")).expect("symlink");
        fs::write(dir.path().join("plugin.toml"), MINIMAL).expect("manifest");
        assert!(matches!(
            PluginManifest::load(dir.path()),
            Err(ManifestError::EntrySymlink(_))
        ));
    }

    #[test]
    fn rejects_unsafe_tool_names() {
        for name in ["/etc/passwd", "../escape", "sub/tool", "..", "."] {
            let text = manifest_text().replace("name = \"chisel\"", &format!("name = \"{name}\""));
            assert!(
                matches!(
                    PluginManifest::parse(&text),
                    Err(ManifestError::UnsafeToolName { .. })
                ),
                "unsafe tool name accepted: {name:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_tools() {
        let text =
            manifest_text().replace("https://example.com/chisel", "http://example.com/chisel");
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidToolUrl { .. })
        ));
        let text = manifest_text().replace(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "not-a-hash",
        );
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidToolSha(_))
        ));
        let text = manifest_text().replace("size = 1234", "size = 0");
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidToolSize { .. })
        ));
        let text = manifest_text().replace("chmod = \"0755\"", "chmod = \"999\"");
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidChmod { .. })
        ));
    }

    #[test]
    fn rejects_duplicate_tools() {
        let tool = manifest_text()
            .split("[[tools]]")
            .nth(1)
            .expect("tool")
            .to_owned();
        let text = format!("{}{}{}", manifest_text(), "[[tools]]", tool);
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::DuplicateTool(_))
        ));
    }

    #[test]
    fn fingerprints_change_with_entry_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_plugin(dir.path(), MINIMAL);
        let manifest = PluginManifest::load(dir.path()).expect("load");
        let first = manifest.fingerprint(dir.path()).expect("fingerprint");
        fs::write(dir.path().join("bin/hello"), b"#!/bin/sh\necho changed\n").expect("write");
        let second = manifest.fingerprint(dir.path()).expect("fingerprint");
        assert_ne!(first, second);
    }

    #[test]
    fn parses_command_entry_and_activation() {
        let text = r#"
schema = 1
id = "dev.example.python"
name = "Python"
version = "0.1.0"
api = 1
entry = { command = ["python3", "main.py"] }
activation = ["project-open", "command:dev.example.python.open"]
"#;
        let manifest = PluginManifest::parse(text).expect("parse");
        assert_eq!(
            manifest.command(Path::new("/plugins/python")),
            vec![OsString::from("python3"), OsString::from("main.py")]
        );
        assert_eq!(
            manifest.activation,
            vec![
                Activation::ProjectOpen,
                Activation::Command("dev.example.python.open".to_owned())
            ]
        );
    }

    #[test]
    fn rejects_activation_outside_the_namespace() {
        let text = MINIMAL.replace(
            "entry = \"bin/hello\"",
            "entry = \"bin/hello\"\nactivation = [\"command:core.quit\"]",
        );
        assert!(matches!(
            PluginManifest::parse(&text),
            Err(ManifestError::InvalidActivation(_))
        ));
    }
}
