//! NDJSON JSON-RPC 2.0 framing for the plugin host.
//!
//! One JSON object per line, UTF-8, no embedded newlines. Host and plugin both send requests,
//! responses, and notifications over the plugin's stdin/stdout.

use std::{
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::capability::Capabilities;

/// The protocol version carried in the handshake.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum bytes in one NDJSON line, including the trailing newline.
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

fn default_jsonrpc() -> String {
    "2.0".to_owned()
}

fn is_jsonrpc(value: &str) -> bool {
    value == "2.0"
}

/// A JSON-RPC id: integer or string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    Number(u64),
    String(String),
}

impl From<u64> for Id {
    fn from(value: u64) -> Self {
        Self::Number(value)
    }
}

impl From<String> for Id {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

/// A request expecting a response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    pub id: Id,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A one-way message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A successful or failed response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    #[serde(default = "default_jsonrpc")]
    pub jsonrpc: String,
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

/// Any message on the wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

/// A JSON-RPC error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn parse_error(message: impl Into<String>) -> Self {
        Self {
            code: -32700,
            message: message.into(),
            data: None,
        }
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self {
            code: -32600,
            message: message.into(),
            data: None,
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: format!("method not found: {method}"),
            data: None,
        }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
            data: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: -32603,
            message: message.into(),
            data: None,
        }
    }

    /// Capability denial. `capability` is the stable id from [`crate::Capability::id`].
    pub fn capability_denied(capability: &str) -> Self {
        Self {
            code: -32001,
            message: format!("capability denied: {capability}"),
            data: Some(serde_json::json!({ "capability": capability })),
        }
    }

    pub fn timeout(method: &str) -> Self {
        Self {
            code: -32002,
            message: format!("request timed out: {method}"),
            data: None,
        }
    }

    pub fn view_invalid(message: impl Into<String>) -> Self {
        Self {
            code: -32003,
            message: message.into(),
            data: None,
        }
    }
}

impl Request {
    pub fn new(id: impl Into<Id>, method: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            id: id.into(),
            method: method.into(),
            params: None,
        }
    }

    pub fn with_params(mut self, params: impl Serialize) -> Self {
        self.params = serde_json::to_value(params).ok();
        self
    }
}

impl Notification {
    pub fn new(method: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            method: method.into(),
            params: None,
        }
    }

    pub fn with_params(mut self, params: impl Serialize) -> Self {
        self.params = serde_json::to_value(params).ok();
        self
    }
}

impl Response {
    pub fn ok(id: impl Into<Id>, result: impl Serialize) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            id: id.into(),
            result: Some(serde_json::to_value(result).unwrap_or(Value::Null)),
            error: None,
        }
    }

    pub fn error(id: impl Into<Id>, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0".to_owned(),
            id: id.into(),
            result: None,
            error: Some(error),
        }
    }
}

impl Message {
    /// Check the envelope invariant: one of request, notification, or response.
    pub fn validate(&self) -> Result<(), RpcError> {
        match self {
            Self::Request(request) => {
                if !is_jsonrpc(&request.jsonrpc) {
                    return Err(RpcError::invalid_request("jsonrpc must be \"2.0\""));
                }
                if request.method.trim().is_empty() {
                    return Err(RpcError::invalid_request("method is empty"));
                }
                Ok(())
            }
            Self::Notification(notification) => {
                if !is_jsonrpc(&notification.jsonrpc) {
                    return Err(RpcError::invalid_request("jsonrpc must be \"2.0\""));
                }
                if notification.method.trim().is_empty() {
                    return Err(RpcError::invalid_request("method is empty"));
                }
                Ok(())
            }
            Self::Response(response) => {
                if !is_jsonrpc(&response.jsonrpc) {
                    return Err(RpcError::invalid_request("jsonrpc must be \"2.0\""));
                }
                if response.result.is_some() == response.error.is_some() {
                    return Err(RpcError::invalid_request(
                        "response must carry exactly one of result or error",
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Read one message and report the bytes it occupied on the wire.
///
/// Returns `Ok(None)` on EOF. The size lets a host bound the memory a plugin can make it
/// buffer, independent of how many messages arrive.
pub fn read_message_sized<R: BufRead>(reader: &mut R) -> io::Result<Option<(Message, usize)>> {
    loop {
        // Read through a bounded view so an oversized line is rejected without
        // buffering more than MAX_LINE_BYTES + 1 bytes.
        let mut line = Vec::new();
        let mut limited = (&mut *reader).take((MAX_LINE_BYTES + 1) as u64);
        let read = limited.read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(None);
        }
        if line.len() > MAX_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("plugin message exceeds {MAX_LINE_BYTES} bytes"),
            ));
        }
        let text = std::str::from_utf8(&line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
            .trim_end_matches(['\n', '\r']);
        if text.trim().is_empty() {
            continue;
        }
        let message: Message = serde_json::from_str(text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        message
            .validate()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.message))?;
        return Ok(Some((message, line.len())));
    }
}

/// Read one message. Returns `Ok(None)` on EOF.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<Message>> {
    Ok(read_message_sized(reader)?.map(|(message, _)| message))
}

/// Encode one message as a single NDJSON line, including the trailing newline.
///
/// The result never exceeds [`MAX_LINE_BYTES`]. A host can queue the bytes and write them
/// from a dedicated thread, so a plugin that stops reading its input cannot block a caller.
pub fn encode_message(message: &Message) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if line.len() + 1 > MAX_LINE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("plugin message exceeds {MAX_LINE_BYTES} bytes"),
        ));
    }
    line.push(b'\n');
    Ok(line)
}

/// Write one message followed by a newline and flush.
pub fn write_message<W: Write>(writer: &mut W, message: &Message) -> io::Result<()> {
    let line = encode_message(message)?;
    writer.write_all(&line)?;
    writer.flush()
}

/// Handshake parameters sent by the host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    pub protocol: u32,
    pub host_version: String,
    pub plugin_id: String,
    pub granted: Capabilities,
    #[serde(default)]
    pub project: Option<ProjectInfo>,
    #[serde(default)]
    pub config: Value,
    pub theme: ThemeInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub root: PathBuf,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeInfo {
    pub dark: bool,
    pub name: String,
}

/// Handshake result sent by the plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub protocol: u32,
    pub plugin: PluginInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub version: String,
}

/// The method a service call names.
///
/// A service call arrives as a JSON-RPC request, so its method travels in the envelope
/// rather than in the parameters.
pub fn method_of(params: &Value) -> Result<&str, RpcError> {
    params
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_request("missing `method`"))
}

/// The parameters of a service call.
///
/// The parameters must be an object: the host reads them by key, so a missing or
/// non-object parameter block is a malformed call rather than an empty one.
pub fn params_object(params: &Value) -> Result<&Map<String, Value>, RpcError> {
    params
        .get("params")
        .and_then(Value::as_object)
        .ok_or_else(|| RpcError::invalid_params("`params` must be an object"))
}

/// A required string parameter.
///
/// The error names the key, so the plugin can tell which argument was wrong.
pub fn required_str<'a>(params: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params(format!("missing string `{key}`")))
}

/// A required unsigned integer parameter.
///
/// The error names the key, so the plugin can tell which argument was wrong.
pub fn required_u64(params: &Map<String, Value>, key: &str) -> Result<u64, RpcError> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| RpcError::invalid_params(format!("missing unsigned integer `{key}`")))
}

/// An optional unsigned integer parameter.
///
/// An absent key and an explicit null both mean "unset"; a value of the wrong type is an
/// error rather than an absent value.
pub fn optional_u64(params: &Map<String, Value>, key: &str) -> Result<Option<u64>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            RpcError::invalid_params(format!("`{key}` must be an unsigned integer"))
        }),
    }
}

/// An optional string parameter.
///
/// An absent key and an explicit null both mean "unset"; a value of the wrong type is an
/// error rather than an absent value.
pub fn optional_str(params: &Map<String, Value>, key: &str) -> Result<Option<String>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| RpcError::invalid_params(format!("`{key}` must be a string"))),
    }
}

/// Method names used by both sides.
pub mod method {
    /// Declares the service methods and the list of their names.
    ///
    /// A service method is a plugin → host call that the host's capability table governs.
    /// The host checks that table against [`SERVICE_METHODS`], so declaring a constant and
    /// registering its name together is what keeps a new method from reaching a host that
    /// never granted it a capability.
    macro_rules! service_methods {
        ($($(#[$meta:meta])* $name:ident = $value:literal),* $(,)?) => {
            $(
                $(#[$meta])*
                #[doc = concat!("The `", $value, "` service method.")]
                pub const $name: &str = $value;
            )*

            /// Every service method name, in declaration order.
            pub const SERVICE_METHODS: &[&str] = &[$($value),*];
        };
    }

    // Host → plugin
    pub const HOST_INITIALIZE: &str = "host/initialize";
    pub const HOST_INFO: &str = "host/info";
    pub const HOST_LOG: &str = "host/log";
    pub const HOST_INITIALIZED: &str = "host/initialized";
    pub const HOST_SHUTDOWN: &str = "host/shutdown";
    pub const HOST_RELOAD_CONFIG: &str = "host/reloadConfig";
    pub const HOST_THEME_CHANGED: &str = "host/themeChanged";
    pub const COMMAND_INVOKE: &str = "command/invoke";
    pub const MENU_RESOLVE: &str = "menu/resolve";
    pub const VIEW_RENDER: &str = "view/render";
    pub const VIEW_EVENT: &str = "view/event";
    pub const VIEW_CLOSED: &str = "view/closed";

    // Plugin → host: registration
    pub const UI_REGISTER_COMMAND: &str = "ui/registerCommand";
    pub const UI_REGISTER_MENU: &str = "ui/registerMenu";
    pub const UI_REGISTER_SIDEBAR_SECTION: &str = "ui/registerSidebarSection";
    pub const UI_REGISTER_SIDEBAR_ITEM: &str = "ui/registerSidebarItem";
    pub const UI_REGISTER_STATUS_ITEM: &str = "ui/registerStatusItem";
    pub const UI_REGISTER_PANE_TYPE: &str = "ui/registerPaneType";
    pub const UI_REGISTER_SETTINGS_PAGE: &str = "ui/registerSettingsPage";

    // Plugin → host: UI operations
    pub const UI_OPEN_PANE: &str = "ui/openPane";
    pub const UI_CLOSE_PANE: &str = "ui/closePane";
    pub const UI_FOCUS_PANE: &str = "ui/focusPane";
    pub const UI_INVALIDATE_PANE: &str = "ui/invalidatePane";
    pub const UI_UPDATE_SIDEBAR_ITEM: &str = "ui/updateSidebarItem";
    pub const UI_SET_STATUS_ITEM: &str = "ui/setStatusItem";
    pub const UI_NOTIFY: &str = "ui/notify";
    pub const UI_CONFIRM: &str = "ui/confirm";
    pub const UI_PROMPT: &str = "ui/prompt";

    // Plugin → host: the service methods a capability table must cover
    service_methods! {
        // Terminal
        TERMINAL_LIST = "terminal/list",
        TERMINAL_GET = "terminal/get",
        TERMINAL_SNAPSHOT = "terminal/snapshot",
        TERMINAL_WRITE = "terminal/write",
        TERMINAL_SEND_LINE = "terminal/sendLine",
        TERMINAL_PASTE = "terminal/paste",
        TERMINAL_FOCUS = "terminal/focus",
        TERMINAL_SELECTION = "terminal/selection",
        TERMINAL_COPY = "terminal/copy",
        /// Reserved: the capability exists, but no host service dispatches this method yet.
        TERMINAL_SUBSCRIBE = "terminal/subscribe",
        SESSION_CREATE = "session/create",

        // Listeners and connections
        LISTENER_START = "listener/start",
        LISTENER_STOP = "listener/stop",
        LISTENER_LIST = "listener/list",
        LISTENER_UPDATE = "listener/update",
        CONNECTION_LIST = "connection/list",
        CONNECTION_GET = "connection/get",
        CONNECTION_SET_WIRE = "connection/setWire",
        CONNECTION_CLOSE = "connection/close",

        // Transfers, tools, HTTP, processes
        TRANSFER_UPLOAD = "transfer/upload",
        TRANSFER_DOWNLOAD = "transfer/download",
        TRANSFER_CANCEL = "transfer/cancel",
        TRANSFER_LIST = "transfer/list",
        TOOL_LIST = "tool/list",
        TOOL_INSTALL = "tool/install",
        TOOL_REMOVE = "tool/remove",
        TOOL_PATH = "tool/path",
        HTTP_SERVE = "http/serve",
        HTTP_STOP = "http/stop",
        PROCESS_SPAWN = "process/spawn",
        PROCESS_WRITE = "process/write",
        PROCESS_KILL = "process/kill",
        PROCESS_LIST = "process/list",

        // Notes, clipboard, storage, variables, events
        NOTES_APPEND = "notes/append",
        NOTES_FINDING = "notes/finding",
        CLIPBOARD_READ = "clipboard/read",
        CLIPBOARD_WRITE = "clipboard/write",
        STORAGE_GET = "storage/get",
        STORAGE_SET = "storage/set",
        STORAGE_DELETE = "storage/delete",
        STORAGE_LIST = "storage/list",
        VARS_DEFINE = "vars/define",
        VARS_GET = "vars/get",
        VARS_SET = "vars/set",
        VARS_LIST = "vars/list",
        VARS_DELETE = "vars/delete",
        EVENTS_SUBSCRIBE = "events/subscribe",
        EVENTS_UNSUBSCRIBE = "events/unsubscribe",
    }

    // Plugin → host: logs
    pub const LOG_EMIT: &str = "log/emit";
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn request_round_trip() {
        let message = Message::Request(
            Request::new(1u64, method::LISTENER_START)
                .with_params(serde_json::json!({ "bind": "127.0.0.1:4444" })),
        );
        let mut buffer = Vec::new();
        write_message(&mut buffer, &message).expect("write");
        assert!(buffer.ends_with(b"\n"));
        let mut cursor = Cursor::new(buffer);
        let read = read_message(&mut cursor).expect("read").expect("message");
        assert_eq!(read, message);
    }

    #[test]
    fn service_method_names_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for name in method::SERVICE_METHODS {
            assert!(seen.insert(*name), "`{name}` is declared twice");
        }
        assert!(!method::SERVICE_METHODS.is_empty());
    }

    #[test]
    fn notification_round_trip() {
        let message = Message::Notification(
            Notification::new("event/listener.accepted")
                .with_params(serde_json::json!({ "listener": "l1" })),
        );
        let mut buffer = Vec::new();
        write_message(&mut buffer, &message).expect("write");
        let mut cursor = Cursor::new(buffer);
        assert_eq!(read_message(&mut cursor).expect("read"), Some(message));
    }

    #[test]
    fn response_round_trip_and_invariant() {
        let message = Message::Response(Response::error(
            2u64,
            RpcError::capability_denied("process"),
        ));
        let mut buffer = Vec::new();
        write_message(&mut buffer, &message).expect("write");
        let mut cursor = Cursor::new(buffer);
        assert_eq!(read_message(&mut cursor).expect("read"), Some(message));

        let bad = Message::Response(Response {
            jsonrpc: "2.0".to_owned(),
            id: Id::Number(3),
            result: Some(Value::Null),
            error: Some(RpcError::internal("both")),
        });
        assert!(bad.validate().is_err());
    }

    #[test]
    fn skips_blank_lines() {
        let mut cursor =
            Cursor::new(b"\n\r\n{\"jsonrpc\":\"2.0\",\"method\":\"host/initialized\"}\n");
        let message = read_message(&mut cursor).expect("read").expect("message");
        assert!(matches!(message, Message::Notification(_)));
        assert!(read_message(&mut cursor).expect("eof").is_none());
    }

    #[test]
    fn rejects_oversized_lines() {
        let mut line = vec![b' '; MAX_LINE_BYTES + 1];
        line.push(b'\n');
        let mut cursor = Cursor::new(line);
        let error = read_message(&mut cursor).expect_err("oversized");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn accepts_a_line_at_the_size_limit() {
        let message = Message::Notification(Notification::new("host/initialized"));
        let mut line = serde_json::to_vec(&message).expect("serialize");
        assert!(line.len() + 1 < MAX_LINE_BYTES);
        line.resize(MAX_LINE_BYTES - 1, b' ');
        line.push(b'\n');
        assert_eq!(line.len(), MAX_LINE_BYTES);

        let mut cursor = Cursor::new(line);
        assert_eq!(read_message(&mut cursor).expect("read"), Some(message));
    }

    #[test]
    fn rejects_invalid_json() {
        let mut cursor = Cursor::new(b"not json\n");
        let error = read_message(&mut cursor).expect_err("invalid");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn handshake_types_round_trip() {
        let params = InitializeParams {
            protocol: PROTOCOL_VERSION,
            host_version: "0.1.0".to_owned(),
            plugin_id: "dev.voidterm.pentest".to_owned(),
            granted: Capabilities::default(),
            project: Some(ProjectInfo {
                root: PathBuf::from("/engagements/acme"),
                name: "acme".to_owned(),
            }),
            config: Value::Null,
            theme: ThemeInfo {
                dark: true,
                name: "Void".to_owned(),
            },
        };
        let json = serde_json::to_value(&params).expect("serialize");
        assert_eq!(json["hostVersion"], "0.1.0");
        assert_eq!(json["pluginId"], "dev.voidterm.pentest");
        let parsed: InitializeParams = serde_json::from_value(json).expect("deserialize");
        assert_eq!(parsed, params);
    }
}
