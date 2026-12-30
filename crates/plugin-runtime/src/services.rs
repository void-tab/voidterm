//! Composition of the `net` mechanisms behind the plugin host service boundary.

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Duration,
};

use auto::{Event, EventBus};
use crossbeam_channel::{Receiver, Sender};
use net::{
    ConnectionId, ListenerState, NetError, NetEvent, WireMode,
    http::{FileServer, HttpConfig, HttpHandle},
    listener::ListenerService,
    tools::{Fetcher, ToolManager},
};
use plugin::PluginId;
use plugin::protocol::{
    RpcError, method, method_of, optional_str, optional_u64, params_object, required_str,
    required_u64,
};
use plugin_host::HostServices;

use serde_json::{Map, Value, json};
use tracing::{debug, warn};

/// One HTTP server handle together with the plugin that started it.
struct HttpServer {
    plugin: PluginId,
    handle: HttpHandle,
}

/// The non-UI service adapter injected into the plugin supervisor.
///
/// It owns the process-wide listener service and verified tool manager, keeps HTTP server
/// handles so they can be stopped by id, holds each plugin's manifest-declared tools, and
/// forwards network events to the caller's channel.
pub struct RuntimeServices {
    project_root: Option<PathBuf>,
    net_events: Sender<NetEvent>,
    listener: ListenerService,
    listener_owners: Mutex<HashMap<u64, PluginId>>,
    tool_manager: ToolManager,
    fetcher: Arc<dyn Fetcher>,
    tools: Mutex<HashMap<PluginId, Vec<plugin::ToolSpec>>>,
    http: Mutex<HashMap<u64, HttpServer>>,
    /// The directory the plugin data lives in.
    data_dir: std::path::PathBuf,
    /// The key-value stores of the plugins that used them.
    stores: crate::storage::PluginStores,
    /// The child processes plugins started.
    processes: crate::processes::PluginProcesses,
    /// Connections already attached to a terminal; the receiver clone must not be read twice.
    attached: Mutex<BTreeSet<u64>>,
}

impl RuntimeServices {
    /// Build the adapter.
    ///
    /// `project_root` scopes relative HTTP roots; `net_events` receives listener and
    /// connection lifecycle events; `tool_cache` is the verified tool directory; `fetcher`
    /// supplies bytes to [`ToolManager`].
    pub fn new(
        project_root: Option<PathBuf>,
        net_events: Sender<NetEvent>,
        tool_cache: PathBuf,
        fetcher: Arc<dyn Fetcher>,
    ) -> Self {
        Self {
            project_root,
            listener: ListenerService::new(net_events.clone()),
            listener_owners: Mutex::new(HashMap::new()),
            net_events,
            tool_manager: ToolManager::new(tool_cache),
            fetcher,
            tools: Mutex::new(HashMap::new()),
            http: Mutex::new(HashMap::new()),
            data_dir: plugin::install::data_dir(),
            stores: crate::storage::PluginStores::default(),
            processes: crate::processes::PluginProcesses::default(),
            attached: Mutex::new(BTreeSet::new()),
        }
    }

    /// Put the plugin data under `dir` instead of the XDG data directory.
    pub fn with_data_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.data_dir = dir.clone();
        self.stores = crate::storage::PluginStores::new(dir);
        self
    }

    /// The channel receiving network lifecycle events.
    pub fn net_events(&self) -> &Sender<NetEvent> {
        &self.net_events
    }

    /// The listener service owned by this adapter.
    pub fn listener_service(&self) -> &ListenerService {
        &self.listener
    }

    /// The verified tool cache owned by this adapter.
    pub fn tool_manager(&self) -> &ToolManager {
        &self.tool_manager
    }

    /// Record the tools declared by a plugin's manifest.
    ///
    /// The host calls this when a plugin starts; the declaration replaces any previous one.
    /// Installs only ever use these specs, never request parameters.
    pub fn register_plugin_tools(&self, plugin: PluginId, tools: Vec<plugin::ToolSpec>) {
        self.tools_guard().insert(plugin, tools);
    }

    /// Forget a stopped plugin's declared tools.
    pub fn unregister_plugin_tools(&self, plugin: &PluginId) -> Option<Vec<plugin::ToolSpec>> {
        self.tools_guard().remove(plugin)
    }

    fn tools_guard(&self) -> MutexGuard<'_, HashMap<PluginId, Vec<plugin::ToolSpec>>> {
        self.tools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn declared_tools(&self, plugin: &PluginId) -> Result<Vec<plugin::ToolSpec>, RpcError> {
        self.tools_guard().get(plugin).cloned().ok_or_else(|| {
            RpcError::invalid_params(format!("unknown plugin `{plugin}`: no tools registered"))
        })
    }

    fn declared_tool(&self, plugin: &PluginId, id: &str) -> Result<plugin::ToolSpec, RpcError> {
        self.declared_tools(plugin)?
            .into_iter()
            .find(|tool| tool.id == id)
            .ok_or_else(|| {
                RpcError::invalid_params(format!("unknown tool `{id}` for plugin `{plugin}`"))
            })
    }

    fn listener_owners(&self) -> MutexGuard<'_, HashMap<u64, PluginId>> {
        self.listener_owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn http_servers(&self) -> MutexGuard<'_, HashMap<u64, HttpServer>> {
        self.http
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl RuntimeServices {
    /// Take one accepted connection for a plugin and hand it to the UI.
    ///
    /// Only the listener's owner may attach, and only once: the receiver clone shares the
    /// channel, so two consumers would steal each other's bytes.
    pub fn attach_connection(
        &self,
        plugin: &PluginId,
        id: u64,
    ) -> Result<net::ConnectionHandle, RpcError> {
        let handle = self
            .listener
            .connection(id as ConnectionId)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown connection `{id}`")))?;
        let owner = self
            .listener_owners()
            .get(&handle.listener)
            .cloned()
            .ok_or_else(|| {
                RpcError::invalid_params(format!(
                    "unknown connection `{id}`: its listener is not owned by a plugin"
                ))
            })?;
        if owner != *plugin {
            return Err(RpcError::invalid_params(format!(
                "connection `{id}` is owned by another plugin"
            )));
        }
        if !self.attached().insert(id) {
            return Err(RpcError::invalid_params(format!(
                "connection `{id}` is already attached to a terminal"
            )));
        }
        Ok(handle)
    }

    fn attached(&self) -> MutexGuard<'_, BTreeSet<u64>> {
        self.attached
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl HostServices for RuntimeServices {
    fn plugin_started(&self, plugin: &PluginId, tools: &[plugin::ToolSpec]) {
        self.register_plugin_tools(plugin.clone(), tools.to_vec());
    }

    fn plugin_stopped(&self, plugin: &PluginId) {
        self.release_plugin(plugin);
        self.processes.release(plugin);
    }

    fn terminal(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "terminal"))
    }

    fn session_create(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "session creation"))
    }

    fn listener(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::LISTENER_START => {
                let params = params_object(params)?;
                let bind = required_str(params, "bind")?
                    .parse::<SocketAddr>()
                    .map_err(|error| {
                        RpcError::invalid_params(format!("invalid `bind`: {error}"))
                    })?;
                let wire = parse_wire(params.get("wire"))?;
                let max_connections = optional_u64(params, "maxConnections")?.unwrap_or(4);
                let max_connections = usize::try_from(max_connections).map_err(|_| {
                    RpcError::invalid_params("`maxConnections` is too large for this platform")
                })?;
                let one_shot = match params.get("oneShot") {
                    None => false,
                    Some(value) => value
                        .as_bool()
                        .ok_or_else(|| RpcError::invalid_params("`oneShot` must be a boolean"))?,
                };
                let idle_timeout = duration_ms(params, "idleTimeout")?;

                let config = net::ListenerConfig {
                    bind,
                    wire,
                    max_connections,
                    one_shot,
                    idle_timeout,
                };
                let id = self.listener.start(config).map_err(net_error)?;
                self.listener_owners().insert(id, plugin.clone());
                Ok(json!({ "id": id }))
            }
            method::LISTENER_STOP => {
                let params = params_object(params)?;
                let id = required_u64(params, "id")?;
                let owner =
                    self.listener_owners().get(&id).cloned().ok_or_else(|| {
                        RpcError::invalid_params(format!("unknown listener `{id}`"))
                    })?;
                if owner != *plugin {
                    return Err(RpcError::invalid_params(format!(
                        "listener `{id}` is owned by another plugin"
                    )));
                }
                self.listener.stop(id);
                Ok(json!({}))
            }
            method::LISTENER_LIST => {
                let owners = self.listener_owners();
                let listeners: Vec<Value> = self
                    .listener
                    .list()
                    .into_iter()
                    .filter(|listener| owners.get(&listener.id) == Some(plugin))
                    .map(|listener| {
                        json!({
                            "id": listener.id,
                            "bind": listener.bind.to_string(),
                            "wire": wire_name(listener.wire),
                            "connections": listener.connections,
                            "state": match listener.state {
                                ListenerState::Listening => "listening",
                                ListenerState::Stopped => "stopped",
                            },
                        })
                    })
                    .collect();
                Ok(json!({ "listeners": listeners }))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn connection(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::CONNECTION_CLOSE => {
                let params = params_object(params)?;
                let id = required_u64(params, "id")?;
                let connection = self
                    .listener
                    .connection(id as ConnectionId)
                    .ok_or_else(|| {
                        RpcError::invalid_params(format!("unknown connection `{id}`"))
                    })?;
                let owner = self
                    .listener_owners()
                    .get(&connection.listener)
                    .cloned()
                    .ok_or_else(|| {
                        RpcError::invalid_params(format!(
                            "unknown connection `{id}`: its listener is not owned by a plugin"
                        ))
                    })?;
                if owner != *plugin {
                    return Err(RpcError::invalid_params(format!(
                        "connection `{id}` is owned by another plugin"
                    )));
                }
                self.listener.close(id as ConnectionId);
                Ok(json!({}))
            }
            method::CONNECTION_LIST | method::CONNECTION_GET | method::CONNECTION_SET_WIRE => {
                Err(not_exposed(method))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn transfer(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "transfer"))
    }

    fn tool(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::TOOL_LIST => {
                let tools = self.declared_tools(plugin)?;
                for tool in &tools {
                    net::tools::validate_name(&tool.name).map_err(net_error)?;
                }
                let entries: Vec<Value> = tools
                    .iter()
                    .map(|tool| {
                        let path = self.tool_manager.path(tool);
                        let installed = path.is_file().then(|| path.display().to_string());
                        json!({
                            "id": tool.id,
                            "name": tool.name,
                            "version": tool.version,
                            "platform": tool.platform,
                            "installed": installed,
                            "sha256": tool.sha256,
                            "size": tool.size,
                            "license": tool.license,
                        })
                    })
                    .collect();
                Ok(json!({ "tools": entries }))
            }
            method::TOOL_INSTALL => {
                let params = params_object(params)?;
                let id = required_str(params, "id")?;
                let tool = self.declared_tool(plugin, id)?;
                let path = self
                    .tool_manager
                    .install(&tool, self.fetcher.as_ref())
                    .map_err(net_error)?;
                Ok(json!({ "path": path }))
            }
            method::TOOL_PATH => {
                let params = params_object(params)?;
                let id = required_str(params, "id")?;
                let tool = self.declared_tool(plugin, id)?;
                net::tools::validate_name(&tool.name).map_err(net_error)?;
                Ok(json!({ "path": self.tool_manager.path(&tool) }))
            }
            method::TOOL_REMOVE => {
                let params = params_object(params)?;
                let id = required_str(params, "id")?;
                let tool = self.declared_tool(plugin, id)?;
                self.tool_manager.remove(&tool).map_err(net_error)?;
                Ok(json!({}))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn http(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::HTTP_SERVE => {
                let params = params_object(params)?;
                let root = self.resolve_http_root(plugin, required_str(params, "root")?)?;
                let bind = required_str(params, "bind")?
                    .parse::<SocketAddr>()
                    .map_err(|error| {
                        RpcError::invalid_params(format!("invalid `bind`: {error}"))
                    })?;
                let route = match params.get("route") {
                    None => "/".to_owned(),
                    Some(value) => value
                        .as_str()
                        .ok_or_else(|| RpcError::invalid_params("`route` must be a string"))?
                        .to_owned(),
                };
                let token = match params.get("token") {
                    None => None,
                    Some(Value::Null) => None,
                    Some(value) => {
                        let token = value
                            .as_str()
                            .ok_or_else(|| RpcError::invalid_params("`token` must be a string"))?;
                        // An empty token is not a token: it would let anyone answer the
                        // authorization check with an empty credential.
                        (!token.is_empty()).then(|| token.to_owned())
                    }
                };
                if !bind.ip().is_loopback() && token.is_none() {
                    return Err(RpcError::invalid_params(
                        "non-loopback `bind` requires a `token`",
                    ));
                }
                let ttl = duration_ms(params, "ttlMs")?;
                let max_downloads = optional_u64(params, "maxDownloads")?
                    .map(usize::try_from)
                    .transpose()
                    .map_err(|_| {
                        RpcError::invalid_params("`maxDownloads` is too large for this platform")
                    })?;

                let handle = FileServer::serve(HttpConfig {
                    root,
                    bind,
                    route,
                    token,
                    ttl,
                    max_downloads,
                })
                .map_err(net_error)?;
                let id = handle.id;
                let url = handle.url.clone();
                let token = handle.token.clone();
                self.http_servers().insert(
                    id,
                    HttpServer {
                        plugin: plugin.clone(),
                        handle,
                    },
                );
                Ok(json!({ "id": id, "url": url, "token": token }))
            }
            method::HTTP_STOP => {
                let params = params_object(params)?;
                let id = required_u64(params, "id")?;
                let mut servers = self.http_servers();
                let entry = servers.get(&id).ok_or_else(|| {
                    RpcError::invalid_params(format!("unknown HTTP server `{id}`"))
                })?;
                if entry.plugin != *plugin {
                    return Err(RpcError::invalid_params(format!(
                        "HTTP server `{id}` is owned by another plugin"
                    )));
                }
                let entry = servers
                    .remove(&id)
                    .expect("HTTP server entry was just looked up");
                drop(servers);
                entry.handle.stop();
                Ok(json!({}))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn process(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::PROCESS_SPAWN => {
                let params = params_object(params)?;
                let argv = required_str_list(params, "argv")?;
                let cwd = optional_str(params, "cwd")?;
                let env = optional_env(params, "env")?;
                let stdin = optional_base64(params, "stdin")?;
                self.processes.spawn(plugin, argv, cwd, env, stdin)
            }
            method::PROCESS_WRITE => {
                let params = params_object(params)?;
                let id = required_u64(params, "id")?;
                let bytes = required_base64(params, "data")?;
                self.processes.write(plugin, id, &bytes)?;
                Ok(json!({}))
            }
            method::PROCESS_KILL => {
                let params = params_object(params)?;
                let id = required_u64(params, "id")?;
                self.processes.kill(plugin, id)?;
                Ok(json!({}))
            }
            method::PROCESS_LIST => Ok(json!({ "processes": self.processes.list(plugin) })),
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn notes(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "notes"))
    }

    fn clipboard(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "clipboard"))
    }

    fn storage(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        match method {
            method::STORAGE_GET => {
                let params = params_object(params)?;
                let key = required_str(params, "key")?;
                let value = self.stores.get(plugin, key)?;
                Ok(json!({ "value": value }))
            }
            method::STORAGE_SET => {
                let params = params_object(params)?;
                let key = required_str(params, "key")?.to_owned();
                let value = params.get("value").cloned().unwrap_or(Value::Null);
                self.stores.set(plugin, key, value)?;
                Ok(json!({}))
            }
            method::STORAGE_DELETE => {
                let params = params_object(params)?;
                let key = required_str(params, "key")?;
                let removed = self.stores.delete(plugin, key)?;
                Ok(json!({ "removed": removed }))
            }
            method::STORAGE_LIST => {
                let params = params_object(params)?;
                let prefix = optional_str(params, "prefix")?.unwrap_or_default();
                let keys = self.stores.list(plugin, &prefix)?;
                Ok(json!({ "keys": keys }))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    /// The project's variables are served by the application: they belong to the project
    /// the window has open, and this runtime never sees it.
    fn variables(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        Err(unavailable(method_name(params), "variables"))
    }
}

impl RuntimeServices {
    /// Release every resource a stopped plugin owns.
    ///
    /// Its listeners stop accepting and their connections close, its file servers stop
    /// serving, and its tool declarations are forgotten. Without this a stopped plugin keeps
    /// serving the project directory over HTTP.
    fn release_plugin(&self, plugin: &PluginId) {
        let listeners: Vec<u64> = {
            let mut owners = self.listener_owners();
            let ids: Vec<u64> = owners
                .iter()
                .filter(|(_, owner)| *owner == plugin)
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                owners.remove(id);
            }
            ids
        };
        for id in listeners {
            self.listener.stop_and_close(id);
        }

        let servers: Vec<HttpServer> = {
            let mut servers = self.http_servers();
            let owned: Vec<u64> = servers
                .iter()
                .filter(|(_, server)| server.plugin == *plugin)
                .map(|(id, _)| *id)
                .collect();
            owned
                .into_iter()
                .filter_map(|id| servers.remove(&id))
                .collect()
        };
        for server in servers {
            server.handle.stop();
        }

        self.unregister_plugin_tools(plugin);
    }

    /// Resolve an HTTP root against the project root or the plugin's data directory.
    ///
    /// The path is canonicalized before the check, so `..` cannot escape either scope.
    /// Relative paths require a project root and are joined to it first.
    fn resolve_http_root(&self, plugin: &PluginId, raw: &str) -> Result<PathBuf, RpcError> {
        let path = Path::new(raw);
        let relative = !path.is_absolute();
        let candidate = if relative {
            let project = self.project_root.as_ref().ok_or_else(|| {
                RpcError::invalid_params(
                    "relative `root` requires a project root; pass an absolute path",
                )
            })?;
            project.join(path)
        } else {
            path.to_path_buf()
        };
        let candidate = candidate.canonicalize().map_err(|error| {
            RpcError::invalid_params(format!(
                "cannot resolve root `{}`: {error}",
                candidate.display()
            ))
        })?;

        let inside_project = self
            .project_root
            .as_ref()
            .and_then(|project| project.canonicalize().ok())
            .is_some_and(|project| candidate.starts_with(project));
        let inside_plugin_data = plugin::install::plugin_data_dir(plugin)
            .canonicalize()
            .ok()
            .is_some_and(|data| candidate.starts_with(data));
        if !inside_project && !inside_plugin_data {
            let message = if relative {
                "relative `root` escapes the project root".to_owned()
            } else {
                format!(
                    "root `{}` must be inside the project root or the plugin data directory",
                    candidate.display()
                )
            };
            return Err(RpcError::invalid_params(message));
        }
        Ok(candidate)
    }
}

/// Forward network lifecycle events into the automation bus until the sender disconnects.
///
/// The thread never blocks the network service beyond one channel receive. Errors reported on
/// the network channel are logged rather than published; data-plane traffic stays on the
/// connection channels.
pub fn spawn_event_bridge(receiver: Receiver<NetEvent>, bus: EventBus) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("plugin-runtime-net-events".to_owned())
        .spawn(move || {
            while let Ok(event) = receiver.recv() {
                match event {
                    NetEvent::ListenerStarted { id, bind, wire } => {
                        publish(
                            &bus,
                            Event::ListenerStarted {
                                listener: id.to_string(),
                                bind: bind.to_string(),
                                wire: wire_name(wire).to_owned(),
                            },
                        );
                    }
                    NetEvent::ListenerStopped { id } => {
                        publish(
                            &bus,
                            Event::ListenerStopped {
                                listener: id.to_string(),
                            },
                        );
                    }
                    NetEvent::Accepted {
                        listener,
                        connection,
                        peer,
                        wire,
                    } => {
                        publish(
                            &bus,
                            Event::ListenerAccepted {
                                listener: listener.to_string(),
                                connection: connection.to_string(),
                                peer: peer.to_string(),
                                wire: wire_name(wire).to_owned(),
                            },
                        );
                    }
                    NetEvent::Closed { connection, reason } => {
                        publish(
                            &bus,
                            Event::ConnectionClosed {
                                connection: connection.to_string(),
                                reason,
                            },
                        );
                    }
                    NetEvent::Error { listener, message } => match listener {
                        Some(listener) => {
                            warn!(listener, %message, "network service error");
                        }
                        None => warn!(%message, "network service error"),
                    },
                }
            }
            debug!("network event bridge stopped");
        })
        .expect("spawn network event bridge thread")
}

fn publish(bus: &EventBus, event: Event) {
    let report = bus.publish(event);
    if report.dropped > 0 {
        warn!(
            dropped = report.dropped,
            "automation bus dropped network lifecycle events"
        );
    }
}

fn method_name(params: &Value) -> &str {
    params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("<unknown>")
}

/// A list of strings, such as a command line.
fn required_str_list(params: &Map<String, Value>, key: &str) -> Result<Vec<String>, RpcError> {
    let values = params
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::invalid_params(format!("`{key}` must be an array of strings")))?;
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| RpcError::invalid_params(format!("`{key}` must hold strings")))
        })
        .collect()
}

/// The environment of a child process, as name/value pairs.
fn optional_env(params: &Map<String, Value>, key: &str) -> Result<Vec<(String, String)>, RpcError> {
    let Some(object) = params.get(key).and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut env = Vec::new();
    for (name, value) in object {
        let text = value
            .as_str()
            .ok_or_else(|| RpcError::invalid_params(format!("`{key}.{name}` must be a string")))?;
        if name.is_empty() || name.contains('=') || name.contains('\0') {
            return Err(RpcError::invalid_params(format!(
                "`{key}.{name}` is not a valid environment name"
            )));
        }
        if text.contains('\0') {
            return Err(RpcError::invalid_params(format!(
                "`{key}.{name}` must not contain a null byte"
            )));
        }
        env.push((name.clone(), text.to_owned()));
    }
    Ok(env)
}

/// A base64 payload.
fn required_base64(params: &Map<String, Value>, key: &str) -> Result<Vec<u8>, RpcError> {
    let text = required_str(params, key)?;
    plugin::base64::decode(text)
        .map_err(|error| RpcError::invalid_params(format!("`{key}` is not valid base64: {error}")))
}

/// An optional base64 payload.
fn optional_base64(params: &Map<String, Value>, key: &str) -> Result<Option<Vec<u8>>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => required_base64(params, key).map(Some),
    }
}

fn duration_ms(params: &Map<String, Value>, key: &str) -> Result<Option<Duration>, RpcError> {
    Ok(optional_u64(params, key)?.map(Duration::from_millis))
}

const WIRE_MODES: [WireMode; 4] = [
    WireMode::Cooked,
    WireMode::RemotePty,
    WireMode::Raw,
    WireMode::Binary,
];

/// The wire name used on the JSON-RPC surface and in lifecycle events.
///
/// This mirrors `net`'s `snake_case` serde rename without changing that crate.
fn wire_name(wire: WireMode) -> &'static str {
    match wire {
        WireMode::Cooked => "cooked",
        WireMode::RemotePty => "remote_pty",
        WireMode::Raw => "raw",
        WireMode::Binary => "binary",
    }
}

fn parse_wire(value: Option<&Value>) -> Result<WireMode, RpcError> {
    let Some(value) = value else {
        return Ok(WireMode::Cooked);
    };
    let name = value
        .as_str()
        .ok_or_else(|| RpcError::invalid_params("`wire` must be a string"))?;
    WIRE_MODES
        .into_iter()
        .find(|wire| wire_name(*wire) == name)
        .ok_or_else(|| {
            RpcError::invalid_params(format!(
                "unknown wire mode `{name}`; expected cooked, remote_pty, raw, or binary"
            ))
        })
}

fn net_error(error: NetError) -> RpcError {
    match &error {
        NetError::Invalid(_) | NetError::Unsupported(_) | NetError::NotFound => {
            RpcError::invalid_params(error.to_string())
        }
        NetError::Io(_) | NetError::Closed | NetError::Limit | NetError::Transfer(_) => {
            RpcError::internal(error.to_string())
        }
    }
}

fn unavailable(method: &str, family: &str) -> RpcError {
    let mut error = RpcError::method_not_found(method);
    error.message = format!("{method}: {family} services are not available in this runtime");
    error
}

fn not_exposed(method: &str) -> RpcError {
    let mut error = RpcError::method_not_found(method);
    error.message = format!(
        "{method}: connection inventories are not exposed by this runtime; use connection/close"
    );
    error
}
