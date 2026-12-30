//! Supervisor and host boundary for voidterm plugins.
//!
//! This crate owns the process side of the plugin contract:
//! discovery, approval checks, spawning and supervising one process per plugin, the
//! JSON-RPC handshake, capability enforcement, audit records, and contribution
//! registration. It has no GPUI, terminal, network, or automation dependency; the host
//! injects those boundaries through [`HostUi`] and [`HostServices`].
//!
//! # Threading
//!
//! The supervisor never makes a plugin call on the caller's thread. Each plugin process has
//! a reader thread (stdout), a writer thread (stdin), and a worker thread that dispatches
//! plugin-bound requests. UI and service calls therefore happen on those threads, and
//! [`HostUi`] stays synchronous. Host → plugin writes are queued and performed by the
//! writer thread, so a plugin that stops reading its input can never block a host thread.
//! Callers interact through explicit timeouts ([`Host::request`], [`Host::start`],
//! [`Host::stop`]).
//!
//! # Events
//!
//! Events are delivered through a bounded [`crossbeam_channel::Sender<HostEvent>`] in
//! [`HostConfig::events`]. The supervisor uses `try_send`: when the receiver is gone or the
//! queue is full, the event is dropped so a slow consumer can never block the protocol.
//! Callers create the channel and keep the receiver; [`HostConfig::new`] creates a channel
//! whose receiver is not retained, so the default configuration drops every event.

#![deny(unsafe_code)]

use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, RwLock, RwLockWriteGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Sender, bounded};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use plugin::{Contribution, PluginId, contribution::SidebarItem, install, protocol::RpcError};

/// The owner-only filesystem helpers the host writes the audit log and the plugin log
/// directory with.
///
/// They live in the plugin crate, so the modes a private file is created with are set in
/// one place instead of once per crate.
pub(crate) use plugin::install::{open_append_private, private_dir};

pub mod registry;
pub mod supervisor;

pub use registry::{ContributionKind, ContributionRegistry};
pub use supervisor::Host;
pub use supervisor::queue::Queue as BoundedQueue;

/// Capacity of the host event queue created by [`HostConfig::new`].
pub const EVENT_QUEUE_CAPACITY: usize = 256;

/// The default pane location when `ui/openPane` does not send one.
pub const DEFAULT_PANE_LOCATION: &str = "newTab";

/// The pane location that hosts a pane in the sidebar, under the core sections.
///
/// A plugin pane opened here is drawn by the sidebar instead of the content panel, so a
/// panel the user keeps open next to the terminals does not cost a tab.
pub const SIDEBAR_PANE_LOCATION: &str = "sidebar";

/// Runtime configuration for the supervisor.
///
/// Use [`HostConfig::new`] for the XDG install layout, then override paths for tests or a
/// project-scoped host. `plugins_dir` is the global plugin root; project-local packages are
/// discovered from [`HostConfig::project`] automatically.
#[derive(Clone)]
pub struct HostConfig {
    /// Global installed plugins (`$XDG_CONFIG_HOME/voidterm/plugins` by default).
    pub plugins_dir: PathBuf,
    /// Project root, when one is open; enables `.voidterm/plugins`.
    pub project: Option<PathBuf>,
    /// Display name for the project passed in the handshake.
    pub project_name: Option<String>,
    /// `plugins.toml` enablement and approval state.
    pub state_path: PathBuf,
    /// `audit.jsonl` append-only audit log.
    pub audit_path: PathBuf,
    /// Per-plugin log directory.
    pub log_dir: PathBuf,
    /// Host version reported to plugins.
    pub host_version: String,
    /// Restart a crashed plugin with bounded exponential backoff.
    pub auto_restart: bool,
    /// Bounded, best-effort event sink. See the module documentation.
    pub events: Sender<HostEvent>,
    /// The event source plugins subscribe to. Without one, `events/subscribe` fails.
    pub event_source: Option<Arc<dyn HostEvents>>,
}

impl HostConfig {
    /// Build a configuration from the standard [`plugin::install`] locations.
    pub fn new(
        project: Option<PathBuf>,
        project_name: Option<String>,
        host_version: impl Into<String>,
    ) -> Self {
        let (events, _receiver) = bounded(EVENT_QUEUE_CAPACITY);
        Self {
            plugins_dir: install::plugins_dir(),
            project,
            project_name,
            state_path: install::state_path(),
            audit_path: install::data_dir().join("logs").join("audit.jsonl"),
            log_dir: install::logs_dir(),
            host_version: host_version.into(),
            auto_restart: true,
            events,
            event_source: None,
        }
    }
}

impl Default for HostConfig {
    fn default() -> Self {
        Self::new(None, None, env!("CARGO_PKG_VERSION"))
    }
}

/// A host event delivered to the UI bridge.
#[derive(Clone, Debug)]
pub enum HostEvent {
    Started(PluginId),
    Stopped(PluginId),
    Crashed {
        plugin: PluginId,
        reason: String,
    },
    Contribution {
        plugin: PluginId,
        contribution: Contribution,
    },
    PaneInvalidated {
        plugin: PluginId,
        pane: String,
    },
    Notification {
        plugin: PluginId,
        notification: Notification,
    },
    Log {
        plugin: PluginId,
        line: String,
    },
}

/// A request from a plugin to open a pane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenPaneRequest {
    #[serde(alias = "type", alias = "pane_type")]
    pub pane_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "default_location")]
    pub location: String,
    #[serde(default)]
    pub state: Value,
}

fn default_location() -> String {
    DEFAULT_PANE_LOCATION.to_owned()
}

impl Default for OpenPaneRequest {
    fn default() -> Self {
        Self {
            pane_type: String::new(),
            title: String::new(),
            icon: None,
            location: default_location(),
            state: Value::Null,
        }
    }
}

/// A host-rendered notification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub level: String,
    pub title: String,
    pub body: String,
}

/// A host-rendered confirmation dialog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Confirm {
    pub title: String,
    pub body: String,
    #[serde(default, alias = "confirm_label")]
    pub confirm_label: String,
}

/// A host-rendered prompt. `fields` is the plugin's field description, passed through to the
/// renderer; the result is the submitted values object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub title: String,
    #[serde(default)]
    pub fields: Value,
}

/// The UI boundary injected by the application.
///
/// Implementations must be thread-safe; the supervisor calls them from its reader/worker
/// threads, never from the GPUI thread. The trait stays synchronous on purpose: the UI layer
/// forwards to its own command channel and applies deadlines.
pub trait HostUi: Send + Sync {
    fn register_contribution(&self, plugin: &PluginId, contribution: Contribution);
    fn remove_plugin(&self, plugin: &PluginId);
    fn update_sidebar_item(&self, plugin: &PluginId, item: SidebarItem);
    fn open_pane(&self, plugin: &PluginId, request: OpenPaneRequest) -> Result<String, String>;
    fn close_pane(&self, plugin: &PluginId, pane: &str);
    fn focus_pane(&self, plugin: &PluginId, pane: &str);
    fn invalidate_pane(&self, plugin: &PluginId, pane: &str);
    fn notify(&self, plugin: &PluginId, notification: Notification);
    fn confirm(&self, plugin: &PluginId, confirm: Confirm) -> bool;
    fn prompt(&self, plugin: &PluginId, prompt: Prompt) -> Option<Value>;
}

/// The core service boundary injected by the application.
///
/// Each method handles one capability family. The supervisor routes a plugin request by its
/// method name and passes `{ "method": "<full method>", "params": <plugin params> }` so the
/// service can distinguish operations within a family without this crate depending on the
/// concrete service types.
///
/// The two lifecycle methods bracket every plugin: `plugin_started` runs once the plugin
/// completed its handshake, `plugin_stopped` runs when it stops, crashes, or fails to start.
/// An implementation must release everything the plugin owns in `plugin_stopped`; the host
/// never cleans up service state on the plugin's behalf.
///
/// The families that need the window — terminals, sessions, clipboard, notes, transfers —
/// are served by the application, which composes its own implementation with the
/// non-UI adapter from `plugin-runtime`.
pub trait HostServices: Send + Sync {
    /// A plugin is ready. `tools` are the tools its manifest declared.
    fn plugin_started(&self, plugin: &PluginId, tools: &[plugin::ToolSpec]);

    /// A plugin is gone. Release every resource it owns.
    fn plugin_stopped(&self, plugin: &PluginId);

    fn terminal(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn session_create(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn listener(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn connection(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn transfer(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn tool(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn http(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn process(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn notes(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn clipboard(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    fn storage(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
    /// The project's variables: the values the user edits and the plugins read.
    fn variables(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError>;
}

/// One audit-log line. Records never contain terminal output, clipboard contents, file
/// contents, or raw request parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub ts_ms: u64,
    pub plugin: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Append-only NDJSON audit log created with mode `0600`.
pub struct AuditLog {
    file: Mutex<File>,
}

impl AuditLog {
    /// Open (or create) the audit log. The parent directory is created with mode `0700`.
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            private_dir(parent)?;
        }
        let file = open_append_private(path)?;
        Ok(Self {
            file: Mutex::new(file),
        })
    }

    /// Append one record and flush it.
    pub fn record(&self, record: &AuditRecord) -> io::Result<()> {
        let mut line = serde_json::to_vec(record).map_err(io::Error::other)?;
        line.push(b'\n');
        let mut file = lock(&self.file);
        file.write_all(&line)?;
        file.flush()
    }
}

/// The callback an event source uses to deliver one event to a plugin.
pub type EventNotifier = Box<dyn Fn(&PluginId, &str, Value) + Send + Sync>;

/// The event source plugins subscribe to.
///
/// The application owns the event bus; the host only forwards what a plugin subscribed to.
/// Every matching event is delivered to the plugin as an `event/<kind>` notification.
pub trait HostEvents: Send + Sync {
    /// Subscribe `plugin` to the given event kinds.
    ///
    /// `filter` is an optional regular expression matched against the event's line, as the
    /// `terminal.output.line` subscription requires. `notify` is called for every matching
    /// event and must not block.
    fn subscribe(
        &self,
        plugin: &PluginId,
        kinds: &[String],
        filter: Option<&str>,
        notify: EventNotifier,
    ) -> Result<u64, String>;

    /// Cancel a subscription the plugin owns.
    fn unsubscribe(&self, plugin: &PluginId, id: u64) -> Result<(), String>;
}

/// A supervisor error.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("`{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Install(#[from] install::InstallError),
    #[error(transparent)]
    Manifest(#[from] plugin::ManifestError),
    #[error("plugin `{0}` is not installed")]
    UnknownPlugin(PluginId),
    #[error("plugin `{0}` is not approved for its current contents")]
    NotApproved(PluginId),
    #[error("plugin `{0}` is disabled")]
    Disabled(PluginId),
    #[error("plugin `{0}` is already running")]
    AlreadyRunning(PluginId),
    #[error("plugin `{0}` is not running")]
    NotRunning(PluginId),
    #[error("plugin `{plugin}` could not be spawned: {message}")]
    Spawn { plugin: PluginId, message: String },
    #[error("plugin `{plugin}` handshake failed: {message}")]
    Handshake { plugin: PluginId, message: String },
    #[error("plugin `{plugin}` protocol error: {message}")]
    Protocol { plugin: PluginId, message: String },
    #[error("the plugin host is shutting down")]
    ShuttingDown,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(crate) fn write_lock<T>(lock_value: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock_value
        .write()
        .unwrap_or_else(|poison| poison.into_inner())
}
