//! Process supervisor and JSON-RPC dispatcher.
//!
//! The module is split by concern: [`rpc`] frames and routes messages, [`lifecycle`]
//! starts and stops processes, [`spawn`] builds the child command and its threads,
//! [`handshake`] performs `host/initialize`, [`dispatch`] enforces capabilities and routes
//! requests, [`ui`] handles UI methods and notifications, and [`services`] owns the
//! method → capability/family table.
//!
//! Every plugin process gets three threads: a reader that parses the plugin's stdout, a
//! writer that writes queued host messages to the plugin's stdin, and a worker that
//! dispatches plugin-bound requests. Both queues are bounded by bytes and item count, so a
//! plugin can neither make the host buffer without limit nor block a host thread on a pipe
//! it refuses to read.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    process::Child,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use crossbeam_channel::Sender;
use serde_json::{Value, json};

use plugin::{
    Capabilities, Capability, CapabilityGrant, Contribution, PluginId,
    install::{self, Discovery, InstalledPlugin, PluginStateFile},
    protocol::{Id, Notification as RpcNotification, Request, RpcError},
};

use crate::{AuditLog, HostConfig, HostError, HostServices, HostUi, lock, private_dir, write_lock};

mod dispatch;
mod handshake;
mod lifecycle;
pub mod queue;
mod rpc;
mod services;
mod spawn;
mod ui;

pub use services::capability_for_method;

/// `view/invalidate` notification sent by plugins.
const VIEW_INVALIDATE: &str = "view/invalidate";

/// Timeout for the `host/initialize` request during start.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout for the `host/shutdown` request while stopping a plugin.
const SHUTDOWN_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);

/// Grace period for a plugin to exit after stdin closes.
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// Poll interval while waiting for a child to exit.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Timeout for `view/render`.
const RENDER_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the reader waits for the worker to drain queued messages on exit.
const READER_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

/// Bytes a plugin may have queued towards the host before it counts as flooding.
const INBOUND_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Messages a plugin may have queued towards the host before it counts as flooding.
const INBOUND_MAX_ITEMS: usize = 128;

/// Bytes the host may have queued towards one plugin before it counts as unread.
const OUTBOX_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Messages the host may have queued towards one plugin before it counts as unread.
const OUTBOX_MAX_ITEMS: usize = 64;

/// Base delay for restart backoff; doubled per attempt.
const RESTART_BASE_DELAY: Duration = Duration::from_millis(500);

/// Maximum automatic restart attempts after a crash.
const MAX_RESTART_ATTEMPTS: u32 = 5;

struct Running {
    id: PluginId,
    attempt: u32,
    /// Identifies this process instance; a restarted plugin is a different instance.
    generation: u64,
    /// The capabilities this instance may use: the declared set narrowed by the user's
    /// grant. Every capability check consults this, never the declaration.
    capabilities: Capabilities,
    /// Host messages waiting to be written to the plugin's stdin.
    outbox: Arc<queue::Queue<Vec<u8>>>,
    /// Why the host killed this instance, if it did.
    kill_reason: Mutex<Option<String>>,
    child: Mutex<Child>,
    log: Mutex<File>,
    stopping: AtomicBool,
    dead: AtomicBool,
}

struct Pending {
    plugin: String,
    /// The plugin instance that owns the request.
    generation: u64,
    sender: Sender<Result<Value, RpcError>>,
}

enum Inbound {
    Request(Request),
    Notification(RpcNotification),
    /// Reader finished; the worker acknowledges after draining earlier messages.
    Finished(Sender<()>),
}

/// The plugin host: discovery, approval state, process supervision, and dispatch.
pub struct Host {
    inner: Arc<HostInner>,
}

impl Host {
    /// Create a supervisor, load approval state, discover plugins, and open the audit log.
    pub fn new(
        config: HostConfig,
        ui: Arc<dyn HostUi>,
        services: Arc<dyn HostServices>,
    ) -> Result<Self, HostError> {
        let audit = AuditLog::open(&config.audit_path).map_err(|source| HostError::Io {
            path: config.audit_path.clone(),
            source,
        })?;
        private_dir(&config.log_dir).map_err(|source| HostError::Io {
            path: config.log_dir.clone(),
            source,
        })?;
        let state = install::load_state_from(&config.state_path)?;
        let project_dir = config.project.as_deref().map(install::project_plugins_dir);
        let discovery = install::discover_in(&config.plugins_dir, project_dir.as_deref(), &state);
        Ok(Self {
            inner: Arc::new(HostInner {
                config,
                ui,
                services,
                audit,
                state: Mutex::new(state),
                discovery: RwLock::new(discovery),
                registry: Mutex::new(crate::ContributionRegistry::new()),
                running: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                panes: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                next_generation: AtomicU64::new(1),
                restart_epoch: Mutex::new(HashMap::new()),
                shutting_down: AtomicBool::new(false),
                dropping: AtomicBool::new(false),
                starting: Mutex::new(HashSet::new()),
            }),
        })
    }

    /// Rescan the global and project plugin directories using the current approval state.
    pub fn discover(&self) -> Discovery {
        self.inner.refresh_discovery()
    }

    /// Every registered contribution in deterministic order.
    pub fn contributions(&self) -> Vec<(PluginId, Contribution)> {
        lock(&self.inner.registry).entries()
    }

    /// Whether a plugin process is supervised (starting, ready, or stopping).
    pub fn is_running(&self, id: &PluginId) -> bool {
        lock(&self.inner.running).contains_key(id.as_str())
    }

    /// Whether `id` may use `capability`, checking the running instance's grant first
    /// and otherwise the granted capabilities of the installed package.
    pub fn allows(&self, id: &PluginId, capability: Capability) -> bool {
        if let Some(running) = lock(&self.inner.running).get(id.as_str()) {
            return running.capabilities.allows(capability);
        }
        self.inner
            .discovery
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .plugins
            .iter()
            .find(|plugin| &plugin.id == id)
            .is_some_and(|plugin| plugin.granted_capabilities().allows(capability))
    }

    /// Approve the current fingerprint of `plugin` and persist the state file.
    ///
    /// The whole declared capability set is granted.
    pub fn approve(&self, plugin: &InstalledPlugin, at: String) -> Result<(), HostError> {
        let grant = CapabilityGrant::all(&plugin.manifest.capabilities);
        self.approve_with_grants(plugin, &grant, at)
    }

    /// Approve `plugin` with a granted subset of its declared capabilities.
    ///
    /// The grant is part of the approval: the recorded fingerprint covers it, so a grant
    /// that changes later asks the user again instead of silently widening the plugin.
    pub fn approve_with_grants(
        &self,
        plugin: &InstalledPlugin,
        grant: &CapabilityGrant,
        at: String,
    ) -> Result<(), HostError> {
        let mut state = lock(&self.inner.state);
        install::approve_with_grants(&mut state, plugin, grant, at)?;
        install::save_state_to(&self.inner.config.state_path, &state)?;
        drop(state);
        self.inner.refresh_discovery();
        self.inner.record_audit(
            plugin.id.clone(),
            "plugin/approve",
            None,
            "ok",
            Some(grant.ids().join(", ")),
        );
        Ok(())
    }

    /// Enable or disable a plugin and persist the state file.
    ///
    /// The state is keyed by the package's state key: the plugin id for a global package and
    /// `<id>@<project>` for a project-local one, so enabling a project-local plugin never
    /// touches the global package with the same id.
    pub fn set_enabled(&self, id: &PluginId, enabled: bool) -> Result<(), HostError> {
        let plugin = self.inner.find_installed(id)?;
        let mut state = lock(&self.inner.state);
        state
            .plugins
            .entry(plugin.state_key.clone())
            .or_default()
            .enabled = enabled;
        install::save_state_to(&self.inner.config.state_path, &state)?;
        drop(state);
        self.inner.refresh_discovery();
        self.inner.record_audit(
            id.clone(),
            "plugin/enable",
            None,
            if enabled { "on" } else { "off" },
            None,
        );
        Ok(())
    }

    /// Start an approved plugin and complete the handshake.
    pub fn start(&self, id: &PluginId) -> Result<(), HostError> {
        self.inner.bump_epoch(id);
        Arc::clone(&self.inner).start_with_attempt(id, 0)
    }

    /// Send a host → plugin request and wait up to `timeout`.
    pub fn request(
        &self,
        id: &PluginId,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let running = lock(&self.inner.running)
            .get(id.as_str())
            .cloned()
            .ok_or_else(|| RpcError::internal(format!("plugin `{id}` is not running")))?;
        self.inner.request_on(&running, method, params, timeout)
    }

    /// Send a JSON-RPC notification to a running plugin without waiting for a response.
    ///
    /// This only queues the notification on the plugin's stdin; it never waits for plugin
    /// output. A plugin that is not running yields [`HostError::NotRunning`].
    pub fn notify(&self, id: &PluginId, method: &str, params: Value) -> Result<(), HostError> {
        let running = lock(&self.inner.running)
            .get(id.as_str())
            .cloned()
            .ok_or_else(|| HostError::NotRunning(id.clone()))?;
        self.inner
            .notify_running(&running, method, params)
            .map_err(|source| HostError::Protocol {
                plugin: id.clone(),
                message: source.to_string(),
            })
    }

    /// Render a pane through the plugin and validate the returned view tree.
    pub fn render(
        &self,
        id: &PluginId,
        pane: &str,
        context: Value,
    ) -> Result<plugin::view::Node, RpcError> {
        let value = self.request(
            id,
            plugin::protocol::method::VIEW_RENDER,
            json!({ "pane": pane, "context": context }),
            RENDER_TIMEOUT,
        )?;
        let node: plugin::view::Node = serde_json::from_value(value)
            .map_err(|error| RpcError::view_invalid(error.to_string()))?;
        plugin::view::validate_view(&node)
            .map_err(|error| RpcError::view_invalid(error.to_string()))?;
        Ok(node)
    }

    /// Gracefully stop a plugin: `host/shutdown`, then stdin close, then kill.
    pub fn stop(&self, id: &PluginId) -> Result<(), HostError> {
        self.inner.bump_epoch(id);
        self.inner.stop_plugin(id)
    }

    /// Stop every supervised plugin. Pending restart attempts are cancelled.
    pub fn shutdown(&self) -> Result<(), HostError> {
        self.inner.shutdown_all()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The host is going away: no plugin may start while the teardown runs.
        self.inner.dropping.store(true, Ordering::SeqCst);
        // Idempotent: a second shutdown sees an empty running map. This keeps a hung
        // child from outliving the application even when the caller never calls shutdown.
        let _ = self.shutdown();
    }
}

struct HostInner {
    config: HostConfig,
    ui: Arc<dyn HostUi>,
    services: Arc<dyn HostServices>,
    audit: AuditLog,
    state: Mutex<PluginStateFile>,
    discovery: RwLock<Discovery>,
    registry: Mutex<crate::ContributionRegistry>,
    running: Mutex<HashMap<String, Arc<Running>>>,
    pending: Mutex<HashMap<Id, Pending>>,
    /// Panes opened by a plugin, mapped to the plugin that owns them.
    panes: Mutex<HashMap<String, PluginId>>,
    next_id: AtomicU64,
    next_generation: AtomicU64,
    restart_epoch: Mutex<HashMap<String, u64>>,
    /// The host is stopping every plugin; a start is refused while it does.
    shutting_down: AtomicBool,
    /// The host is being dropped; no plugin may start any more.
    dropping: AtomicBool,
    /// The plugins whose start is in flight, so two starts cannot race.
    starting: Mutex<HashSet<String>>,
}

impl HostInner {
    fn refresh_discovery(&self) -> Discovery {
        // The state lock is held across the read and the assignment: an approve or an
        // enable that is writing the file at the same time must not be overwritten by a
        // snapshot taken before its write.
        let mut current = lock(&self.state);
        let state = match install::load_state_from(&self.config.state_path) {
            Ok(state) => state,
            Err(error) => {
                tracing::error!(%error, "plugin host: could not reload plugins.toml");
                current.clone()
            }
        };
        let project_dir = self
            .config
            .project
            .as_deref()
            .map(install::project_plugins_dir);
        let discovery =
            install::discover_in(&self.config.plugins_dir, project_dir.as_deref(), &state);
        *write_lock(&self.discovery) = discovery.clone();
        *current = state;
        discovery
    }

    fn find_installed(&self, id: &PluginId) -> Result<InstalledPlugin, HostError> {
        self.refresh_discovery()
            .plugins
            .into_iter()
            .find(|plugin| &plugin.id == id)
            .ok_or_else(|| HostError::UnknownPlugin(id.clone()))
    }

    fn is_current(&self, running: &Arc<Running>) -> bool {
        lock(&self.running)
            .get(running.id.as_str())
            .is_some_and(|current| Arc::ptr_eq(current, running))
    }

    /// Record that `plugin` owns `pane`.
    pub(super) fn claim_pane(&self, pane: &str, plugin: &PluginId) {
        lock(&self.panes).insert(pane.to_owned(), plugin.clone());
    }

    /// Does `plugin` own `pane`?
    ///
    /// A plugin may only act on the panes it opened itself.
    pub(super) fn owns_pane(&self, plugin: &PluginId, pane: &str) -> bool {
        lock(&self.panes)
            .get(pane)
            .is_some_and(|owner| owner == plugin)
    }

    /// Forget every pane a plugin owns.
    pub(super) fn release_panes(&self, plugin: &PluginId) {
        lock(&self.panes).retain(|_, owner| owner != plugin);
    }

    fn bump_epoch(&self, id: &PluginId) -> u64 {
        let mut epochs = lock(&self.restart_epoch);
        let epoch = epochs.entry(id.as_str().to_owned()).or_insert(0);
        *epoch = epoch.saturating_add(1);
        *epoch
    }

    fn epoch(&self, id: &PluginId) -> u64 {
        lock(&self.restart_epoch)
            .get(id.as_str())
            .copied()
            .unwrap_or(0)
    }
}

fn project_name(root: &std::path::Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}
