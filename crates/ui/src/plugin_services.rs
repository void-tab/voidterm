//! The application-side plugin services.
//!
//! The window owns the terminals, the clipboard, and the project notes, so those families
//! are served here. The network families come from [`plugin_runtime::RuntimeServices`], which
//! has no window dependency.

use std::sync::Arc;

use crossbeam_channel::Sender;
use plugin::protocol::{
    method, method_of, optional_str, optional_u64, params_object, required_str, required_u64,
};
use plugin::variables::{VariableDeclaration, VariableError};
use plugin::{PluginId, RpcError, ToolSpec};
use plugin_host::HostServices;
use plugin_runtime::RuntimeServices;
use serde_json::{Map, Value, json};

use crate::plugin_transfers::PluginTransfers;
use crate::plugin_ui::PluginUiBridge;
use crate::variables::VariableStore;

/// Every plugin service the window provides.
pub struct AppServices {
    runtime: Arc<RuntimeServices>,
    bridge: Arc<PluginUiBridge>,
    transfers: PluginTransfers,
    /// The project's variables: the values the user edits and the plugins read.
    variables: Arc<VariableStore>,
}

impl AppServices {
    /// The services of one window.
    ///
    /// `transfer_events` receives the progress of the file transfers plugins start.
    pub fn new(
        runtime: Arc<RuntimeServices>,
        bridge: Arc<PluginUiBridge>,
        transfer_events: Sender<net::transfer::TransferEvent>,
        variables: Arc<VariableStore>,
    ) -> Self {
        Self {
            runtime,
            bridge,
            transfers: PluginTransfers::new(transfer_events),
            variables,
        }
    }
}

impl HostServices for AppServices {
    fn plugin_started(&self, plugin: &PluginId, tools: &[ToolSpec]) {
        self.runtime.plugin_started(plugin, tools);
    }

    fn plugin_stopped(&self, plugin: &PluginId) {
        self.transfers.plugin_stopped(plugin);
        self.runtime.plugin_stopped(plugin);
    }

    fn terminal(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::TERMINAL_LIST => self.bridge.terminal_list().map_err(RpcError::internal),
            method::TERMINAL_GET => {
                let id = required_str(inner, "id")?;
                self.bridge.terminal_get(id).map_err(RpcError::internal)
            }
            method::TERMINAL_SNAPSHOT => {
                let id = required_str(inner, "id")?;
                let rows = optional_u64(inner, "rows")?.map(|rows| rows as u32);
                self.bridge
                    .terminal_snapshot(id, rows)
                    .map_err(RpcError::internal)
            }
            method::TERMINAL_WRITE => {
                let id = required_str(inner, "id")?;
                let bytes = terminal_payload(inner)?;
                self.bridge
                    .terminal_write(id, bytes)
                    .map_err(RpcError::internal)
            }
            method::TERMINAL_SEND_LINE => {
                let id = required_str(inner, "id")?;
                let text = required_str(inner, "text")?;
                self.bridge
                    .terminal_send_line(id, text)
                    .map_err(RpcError::internal)
            }
            method::TERMINAL_PASTE => {
                let id = required_str(inner, "id")?;
                let text = required_str(inner, "text")?;
                self.bridge
                    .terminal_paste(id, text)
                    .map_err(RpcError::internal)
            }
            method::TERMINAL_FOCUS => {
                let id = required_str(inner, "id")?;
                self.bridge.terminal_focus(id).map_err(RpcError::internal)
            }
            method::TERMINAL_SELECTION => {
                let id = required_str(inner, "id")?;
                self.bridge
                    .terminal_selection(id)
                    .map_err(RpcError::internal)
            }
            method::TERMINAL_COPY => {
                let id = required_str(inner, "id")?;
                self.bridge.terminal_copy(id).map_err(RpcError::internal)
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn session_create(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::SESSION_CREATE => {
                let kind = required_str(inner, "kind")?;
                if kind == "connection" {
                    let connection =
                        inner
                            .get("connection")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                RpcError::invalid_params(
                                    "`connection` is required for a connection session",
                                )
                            })?;
                    let title = optional_str(inner, "title")?;
                    let handle = self.runtime.attach_connection(plugin, connection)?;
                    self.bridge
                        .session_attach(handle, title)
                        .map_err(RpcError::internal)
                } else {
                    let cwd = optional_str(inner, "cwd")?;
                    let title = optional_str(inner, "title")?;
                    self.bridge
                        .session_create(kind, cwd, title)
                        .map_err(RpcError::internal)
                }
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn clipboard(&self, _plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::CLIPBOARD_READ => self.bridge.clipboard_read().map_err(RpcError::internal),
            method::CLIPBOARD_WRITE => {
                let text = required_str(inner, "text")?;
                self.bridge
                    .clipboard_write(text)
                    .map_err(RpcError::internal)
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn notes(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::NOTES_APPEND => {
                let space = required_str(inner, "space")?;
                let markdown = required_str(inner, "markdown")?;
                self.bridge
                    .notes_append(plugin, space, markdown)
                    .map_err(RpcError::internal)
            }
            method::NOTES_FINDING => {
                let kind = required_str(inner, "kind")?;
                let title = required_str(inner, "title")?;
                let detail = required_str(inner, "detail")?;
                let host = optional_str(inner, "host")?;
                let severity = optional_str(inner, "severity")?;
                self.bridge
                    .notes_finding(plugin, kind, title, detail, host, severity)
                    .map_err(RpcError::internal)
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn listener(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.listener(plugin, params)
    }

    fn connection(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.connection(plugin, params)
    }

    fn transfer(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::TRANSFER_UPLOAD => {
                let session = required_str(inner, "session")?;
                let local = required_str(inner, "local")?;
                let remote = required_str(inner, "remote")?;
                let verify = optional_bool(inner, "verify")?.unwrap_or(true);
                let chunk = match optional_u64(inner, "chunk")? {
                    Some(size) => {
                        let size = usize::try_from(size)
                            .map_err(|_| RpcError::invalid_params("chunk size is too large"))?;
                        if size == 0 || size > net::transfer::MAX_CHUNK {
                            return Err(RpcError::invalid_params(format!(
                                "chunk size must be between 1 and {} bytes",
                                net::transfer::MAX_CHUNK
                            )));
                        }
                        Some(size)
                    }
                    None => None,
                };
                let target = self
                    .bridge
                    .transfer_session(session)
                    .map_err(RpcError::internal)?;
                let id = self
                    .transfers
                    .upload(
                        plugin,
                        target,
                        std::path::PathBuf::from(local),
                        remote.to_owned(),
                        verify,
                        chunk,
                    )
                    .map_err(RpcError::internal)?;
                Ok(json!({ "id": id }))
            }
            method::TRANSFER_DOWNLOAD => {
                let session = required_str(inner, "session")?;
                let remote = required_str(inner, "remote")?;
                let local = required_str(inner, "local")?;
                let verify = optional_bool(inner, "verify")?.unwrap_or(true);
                let target = self
                    .bridge
                    .transfer_session(session)
                    .map_err(RpcError::internal)?;
                let id = self
                    .transfers
                    .download(
                        plugin,
                        target,
                        remote.to_owned(),
                        std::path::PathBuf::from(local),
                        verify,
                    )
                    .map_err(RpcError::internal)?;
                Ok(json!({ "id": id }))
            }
            method::TRANSFER_CANCEL => {
                let id = required_u64(inner, "id")?;
                self.transfers
                    .cancel(plugin, id)
                    .map_err(RpcError::invalid_params)?;
                Ok(json!({}))
            }
            method::TRANSFER_LIST => {
                let transfers: Vec<Value> = self
                    .transfers
                    .list(plugin)
                    .into_iter()
                    .map(|transfer| {
                        json!({
                            "id": transfer.id,
                            "direction": match transfer.direction {
                                net::transfer::TransferDirection::Upload => "upload",
                                net::transfer::TransferDirection::Download => "download",
                            },
                            "local": transfer.local.display().to_string(),
                            "remote": transfer.remote,
                            "bytes": transfer.bytes,
                            "total": transfer.total,
                            "state": match transfer.state {
                                net::transfer::TransferState::Running => "running",
                                net::transfer::TransferState::Completed => "completed",
                                net::transfer::TransferState::Failed => "failed",
                                net::transfer::TransferState::Cancelled => "cancelled",
                            },
                            "sha256": transfer.sha256,
                            "error": transfer.error,
                        })
                    })
                    .collect();
                Ok(json!({ "transfers": transfers }))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }

    fn tool(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.tool(plugin, params)
    }

    fn http(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.http(plugin, params)
    }

    fn process(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.process(plugin, params)
    }

    fn storage(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        self.runtime.storage(plugin, params)
    }

    /// The project's variables: what the user edits in Settings, and what the plugins read.
    fn variables(&self, plugin: &PluginId, params: &Value) -> Result<Value, RpcError> {
        let method = method_of(params)?;
        let inner = params_object(params)?;
        match method {
            method::VARS_DEFINE => {
                let declaration: VariableDeclaration =
                    serde_json::from_value(Value::Object(inner.clone()))
                        .map_err(|error| RpcError::invalid_params(error.to_string()))?;
                let variable = self
                    .variables
                    .define(&declaration, Some(plugin.as_str()))
                    .map_err(variable_error)?;
                self.bridge.variables_changed();
                Ok(variable_json(&variable))
            }
            method::VARS_GET => {
                let name = required_str(inner, "name")?;
                let variable = self.variables.get(name).ok_or_else(|| {
                    RpcError::invalid_params(format!("`{name}` is not a variable"))
                })?;
                Ok(variable_json(&variable))
            }
            method::VARS_SET => {
                let name = required_str(inner, "name")?;
                let value = inner.get("value").cloned().unwrap_or(Value::Null);
                let variable = self
                    .variables
                    .set_json(name, &value, Some(plugin.as_str()))
                    .map_err(variable_error)?;
                self.bridge.variables_changed();
                Ok(variable_json(&variable))
            }
            method::VARS_LIST => {
                let variables: Vec<Value> =
                    self.variables.list().iter().map(variable_json).collect();
                Ok(json!({ "variables": variables }))
            }
            method::VARS_DELETE => {
                let name = required_str(inner, "name")?;
                let variable = self.variables.get(name).ok_or_else(|| {
                    RpcError::invalid_params(format!("`{name}` is not a variable"))
                })?;
                if variable.owner.as_deref() != Some(plugin.as_str()) {
                    return Err(RpcError::invalid_params(format!(
                        "`{name}` does not belong to the plugin"
                    )));
                }
                let removed = self.variables.remove(name);
                if removed {
                    self.bridge.variables_changed();
                }
                Ok(json!({ "removed": removed }))
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }
}

/// A variable as the plugins see it.
fn variable_json(variable: &crate::variables::Variable) -> Value {
    json!({
        "name": variable.name,
        "type": variable.kind.as_str(),
        "value": variable.value.to_json(),
        "options": variable.options,
        "owner": variable.owner,
        "label": variable.label,
        "description": variable.description,
    })
}

/// Why a variable could not be read or written.
fn variable_error(error: VariableError) -> RpcError {
    match error {
        VariableError::Io(message) => RpcError::internal(message),
        other => RpcError::invalid_params(other.to_string()),
    }
}

fn optional_bool(params: &Map<String, Value>, key: &str) -> Result<Option<bool>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| RpcError::invalid_params(format!("`{key}` must be a boolean"))),
    }
}

/// The bytes a terminal write carries: either base64 or plain text.
fn terminal_payload(params: &Map<String, Value>) -> Result<Vec<u8>, RpcError> {
    if let Some(encoded) = params.get("base64").and_then(Value::as_str) {
        return plugin::base64::decode(encoded).map_err(|error| {
            RpcError::invalid_params(format!("`base64` is not valid base64: {error}"))
        });
    }
    if let Some(text) = params.get("text").and_then(Value::as_str) {
        return Ok(text.as_bytes().to_vec());
    }
    Err(RpcError::invalid_params(
        "a terminal write needs `text` or `base64`",
    ))
}
