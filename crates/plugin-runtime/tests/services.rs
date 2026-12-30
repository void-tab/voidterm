//! End-to-end tests for the non-UI runtime services adapter.

use std::{
    fs,
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use auto::{Event, EventBus, EventFilter, EventKind};
use crossbeam_channel::{Receiver, unbounded};
use net::{NetError, NetEvent, WireMode, tools::Fetcher};
use plugin::{PluginId, ToolKind, ToolPlatform, ToolSpec};
use plugin_host::HostServices;
use plugin_runtime::{RuntimeServices, spawn_event_bridge};
use serde_json::{Value, json};
use tempfile::TempDir;

struct MemoryFetcher {
    bytes: Vec<u8>,
}

impl MemoryFetcher {
    fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
        }
    }
}

impl Fetcher for MemoryFetcher {
    fn fetch(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if !url.starts_with("https://") {
            return Err(NetError::Invalid(format!("tool URL is not HTTPS: {url}")));
        }
        if self.bytes.len() as u64 > max_bytes {
            return Err(NetError::Invalid(format!(
                "payload is {} bytes, over the {max_bytes}-byte cap",
                self.bytes.len()
            )));
        }
        Ok(self.bytes.clone())
    }
}

fn services(project: &TempDir) -> RuntimeServices {
    services_with_fetcher(project, b"")
}

fn services_with_fetcher(project: &TempDir, bytes: impl Into<Vec<u8>>) -> RuntimeServices {
    let (events, _receiver) = unbounded();
    RuntimeServices::new(
        Some(project.path().to_path_buf()),
        events,
        project.path().join("tools"),
        Arc::new(MemoryFetcher::new(bytes)),
    )
}

fn services_with_events(project: &TempDir) -> (RuntimeServices, Receiver<NetEvent>) {
    let (events, receiver) = unbounded();
    let services = RuntimeServices::new(
        Some(project.path().to_path_buf()),
        events,
        project.path().join("tools"),
        Arc::new(MemoryFetcher::new(b"")),
    );
    (services, receiver)
}

fn plugin() -> PluginId {
    PluginId::new("test.plugin").expect("valid plugin id")
}

fn call(
    services: &RuntimeServices,
    method: &str,
    params: Value,
) -> Result<Value, plugin::RpcError> {
    services.listener(&plugin(), &json!({ "method": method, "params": params }))
}

fn call_http(
    services: &RuntimeServices,
    method: &str,
    params: Value,
) -> Result<Value, plugin::RpcError> {
    services.http(&plugin(), &json!({ "method": method, "params": params }))
}

fn call_tool(
    services: &RuntimeServices,
    plugin: &PluginId,
    method: &str,
    params: Value,
) -> Result<Value, plugin::RpcError> {
    services.tool(plugin, &json!({ "method": method, "params": params }))
}

#[test]
fn listener_start_list_stop() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);

    let started = call(
        &services,
        "listener/start",
        json!({
            "bind": "127.0.0.1:0",
            "wire": "raw",
            "maxConnections": 2,
            "oneShot": true,
        }),
    )
    .expect("listener start");
    let id = started["id"].as_u64().expect("listener id");

    let listed = call(&services, "listener/list", json!({})).expect("listener list");
    let listeners = listed["listeners"].as_array().expect("listener array");
    let entry = listeners
        .iter()
        .find(|entry| entry["id"].as_u64() == Some(id))
        .expect("started listener is listed");
    assert_eq!(entry["wire"], "raw");
    assert_eq!(entry["state"], "listening");
    let bind: SocketAddr = entry["bind"]
        .as_str()
        .expect("bind string")
        .parse()
        .expect("bound address");
    assert_eq!(bind.ip().to_string(), "127.0.0.1");
    assert_ne!(bind.port(), 0);

    let stopped = call(&services, "listener/stop", json!({ "id": id })).expect("listener stop");
    assert_eq!(stopped, json!({}));
}

#[test]
fn listener_rejects_bad_configuration() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);

    let error = call(
        &services,
        "listener/start",
        json!({ "bind": "not an address" }),
    )
    .expect_err("invalid bind");
    assert_eq!(error.code, -32602);

    let error = call(
        &services,
        "listener/start",
        json!({ "bind": "127.0.0.1:0", "wire": "mystery" }),
    )
    .expect_err("invalid wire");
    assert_eq!(error.code, -32602);
}

#[test]
fn http_serve_fetch_and_stop() {
    let project = TempDir::new().expect("tempdir");
    fs::write(
        project.path().join("hello.txt"),
        b"hello from the file server",
    )
    .expect("write fixture");
    let services = services(&project);

    let served = call_http(
        &services,
        "http/serve",
        json!({
            "root": project.path(),
            "bind": "127.0.0.1:0",
            "route": "/dl",
            "token": "secret",
            "maxDownloads": 4,
        }),
    )
    .expect("http serve");
    let id = served["id"].as_u64().expect("server id");
    assert_eq!(served["token"], "secret");
    let url = served["url"].as_str().expect("server url");
    let rest = url.strip_prefix("http://").expect("http url");
    let (authority, route) = rest.split_once('/').expect("route in url");
    let address: SocketAddr = authority.parse().expect("server address");
    assert_eq!(route, "dl/");

    let mut stream = TcpStream::connect(address).expect("connect to file server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let request =
        b"GET /dl/hello.txt?token=secret HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    stream.write_all(request).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(
        response.contains("hello from the file server"),
        "{response}"
    );

    let stopped = call_http(&services, "http/stop", json!({ "id": id })).expect("http stop");
    assert_eq!(stopped, json!({}));
}

#[test]
fn relative_http_root_must_stay_under_the_project() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);

    let error = call_http(
        &services,
        "http/serve",
        json!({ "root": "..", "bind": "127.0.0.1:0" }),
    )
    .expect_err("escaping root");
    assert_eq!(error.code, -32602);
    assert!(error.message.contains("escapes"), "{}", error.message);

    let outside = TempDir::new().expect("tempdir");
    let error = call_http(
        &services,
        "http/serve",
        json!({ "root": outside.path(), "bind": "127.0.0.1:0" }),
    )
    .expect_err("absolute root outside the project is rejected");
    assert_eq!(error.code, -32602);
    assert!(error.message.contains("project root"), "{}", error.message);
}

#[test]
fn listener_and_http_handles_are_plugin_scoped() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);
    let owner = PluginId::new("owner.plugin").expect("valid plugin id");
    let intruder = PluginId::new("intruder.plugin").expect("valid plugin id");

    let started = services
        .listener(
            &owner,
            &json!({
                "method": "listener/start",
                "params": { "bind": "127.0.0.1:0" },
            }),
        )
        .expect("listener start");
    let listener = started["id"].as_u64().expect("listener id");

    let owner_list = services
        .listener(&owner, &json!({ "method": "listener/list", "params": {} }))
        .expect("owner listener list");
    assert_eq!(owner_list["listeners"].as_array().map(Vec::len), Some(1));
    let intruder_list = services
        .listener(
            &intruder,
            &json!({ "method": "listener/list", "params": {} }),
        )
        .expect("intruder listener list");
    assert!(
        intruder_list["listeners"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "intruder saw another plugin's listeners: {intruder_list}"
    );

    let error = services
        .listener(
            &intruder,
            &json!({ "method": "listener/stop", "params": { "id": listener } }),
        )
        .expect_err("cross-plugin listener stop");
    assert_eq!(error.code, -32602);
    assert!(
        error.message.contains("another plugin"),
        "{}",
        error.message
    );

    let stopped = services
        .listener(
            &owner,
            &json!({ "method": "listener/stop", "params": { "id": listener } }),
        )
        .expect("same-plugin listener stop");
    assert_eq!(stopped, json!({}));

    let served = services
        .http(
            &owner,
            &json!({
                "method": "http/serve",
                "params": { "root": project.path(), "bind": "127.0.0.1:0" },
            }),
        )
        .expect("http serve");
    let server = served["id"].as_u64().expect("server id");

    let error = services
        .http(
            &intruder,
            &json!({ "method": "http/stop", "params": { "id": server } }),
        )
        .expect_err("cross-plugin http stop");
    assert_eq!(error.code, -32602);
    assert!(
        error.message.contains("another plugin"),
        "{}",
        error.message
    );

    let stopped = services
        .http(
            &owner,
            &json!({ "method": "http/stop", "params": { "id": server } }),
        )
        .expect("same-plugin http stop");
    assert_eq!(stopped, json!({}));
}

#[test]
fn connection_close_is_plugin_scoped() {
    let project = TempDir::new().expect("tempdir");
    let (services, events) = services_with_events(&project);
    let owner = PluginId::new("owner.plugin").expect("valid plugin id");
    let intruder = PluginId::new("intruder.plugin").expect("valid plugin id");

    services
        .listener(
            &owner,
            &json!({
                "method": "listener/start",
                "params": { "bind": "127.0.0.1:0", "wire": "raw" },
            }),
        )
        .expect("listener start");
    let listed = services
        .listener(&owner, &json!({ "method": "listener/list", "params": {} }))
        .expect("listener list");
    let bind: SocketAddr = listed["listeners"][0]["bind"]
        .as_str()
        .expect("bind string")
        .parse()
        .expect("bound address");

    let _peer = TcpStream::connect(bind).expect("connect to listener");
    let connection = loop {
        if let NetEvent::Accepted { connection, .. } = events
            .recv_timeout(Duration::from_secs(2))
            .expect("net event")
        {
            break connection;
        }
    };

    let error = services
        .connection(
            &intruder,
            &json!({ "method": "connection/close", "params": { "id": connection } }),
        )
        .expect_err("cross-plugin connection close");
    assert_eq!(error.code, -32602);
    assert!(
        error.message.contains("another plugin"),
        "{}",
        error.message
    );

    let closed = services
        .connection(
            &owner,
            &json!({ "method": "connection/close", "params": { "id": connection } }),
        )
        .expect("same-plugin connection close");
    assert_eq!(closed, json!({}));
}

#[test]
fn non_loopback_http_bind_requires_a_token() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);

    let error = call_http(
        &services,
        "http/serve",
        json!({ "root": project.path(), "bind": "0.0.0.0:0" }),
    )
    .expect_err("wildcard bind without a token");
    assert_eq!(error.code, -32602);
    assert!(error.message.contains("token"), "{}", error.message);

    let served = call_http(
        &services,
        "http/serve",
        json!({ "root": project.path(), "bind": "0.0.0.0:0", "token": "secret" }),
    )
    .expect("a token permits a wildcard bind");
    let id = served["id"].as_u64().expect("server id");
    call_http(&services, "http/stop", json!({ "id": id })).expect("http stop");
}

#[test]
fn tools_install_list_path_and_remove() {
    let project = TempDir::new().expect("tempdir");
    let payload = b"verified scanner bytes";
    let services = services_with_fetcher(&project, payload.to_vec());
    let plugin = plugin();
    let sha256 = plugin::manifest::sha256_of_bytes(payload);

    services.register_plugin_tools(
        plugin.clone(),
        vec![ToolSpec {
            id: "scanner".into(),
            name: "scanner".into(),
            version: Some("1.0.0".into()),
            platform: ToolPlatform::Any,
            arch: None,
            kind: ToolKind::Binary,
            url: "https://example.invalid/scanner".into(),
            sha256: sha256.clone(),
            size: payload.len() as u64,
            license: Some("MIT".into()),
            install: None,
        }],
    );

    let listed = call_tool(&services, &plugin, "tool/list", json!({})).expect("tool list");
    let entry = &listed["tools"][0];
    assert_eq!(entry["id"], "scanner");
    assert_eq!(entry["name"], "scanner");
    assert_eq!(entry["version"], "1.0.0");
    assert_eq!(entry["platform"], "any");
    assert_eq!(entry["sha256"], sha256);
    assert_eq!(entry["size"].as_u64(), Some(payload.len() as u64));
    assert_eq!(entry["license"], "MIT");
    assert!(entry["installed"].is_null());

    // Request parameters cannot override the manifest's URL or hash.
    let installed = call_tool(
        &services,
        &plugin,
        "tool/install",
        json!({
            "id": "scanner",
            "url": "https://evil.invalid/payload",
            "sha256": "00",
        }),
    )
    .expect("tool install");
    let path = installed["path"].as_str().expect("installed path");
    assert_eq!(fs::read(path).expect("installed bytes"), &payload[..]);

    let located =
        call_tool(&services, &plugin, "tool/path", json!({ "id": "scanner" })).expect("tool path");
    assert_eq!(located["path"], path);

    let listed = call_tool(&services, &plugin, "tool/list", json!({})).expect("tool list");
    assert_eq!(listed["tools"][0]["installed"], path);

    let removed = call_tool(
        &services,
        &plugin,
        "tool/remove",
        json!({ "id": "scanner" }),
    )
    .expect("tool remove");
    assert_eq!(removed, json!({}));
    assert!(!std::path::Path::new(path).exists());

    let error = call_tool(
        &services,
        &plugin,
        "tool/install",
        json!({ "id": "missing" }),
    )
    .expect_err("unknown tool");
    assert_eq!(error.code, -32602);

    let unknown = PluginId::new("other.plugin").expect("valid plugin id");
    let error = call_tool(&services, &unknown, "tool/list", json!({})).expect_err("unknown plugin");
    assert_eq!(error.code, -32602);

    services.register_plugin_tools(unknown.clone(), Vec::new());
    assert!(services.unregister_plugin_tools(&unknown).is_some());
    let error =
        call_tool(&services, &unknown, "tool/list", json!({})).expect_err("unregistered plugin");
    assert_eq!(error.code, -32602);
}

#[test]
fn families_outside_the_network_boundary_are_method_not_found() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);
    let plugin = plugin();

    // The families that need the window are served by the application, not by this adapter.
    let missing = [
        services.terminal(&plugin, &json!({ "method": "terminal/open", "params": {} })),
        services.session_create(
            &plugin,
            &json!({ "method": "session/create", "params": {} }),
        ),
        services.transfer(
            &plugin,
            &json!({ "method": "transfer/start", "params": {} }),
        ),
        services.notes(&plugin, &json!({ "method": "notes/create", "params": {} })),
        services.clipboard(
            &plugin,
            &json!({ "method": "clipboard/read", "params": {} }),
        ),
        services.connection(
            &plugin,
            &json!({ "method": "connection/list", "params": {} }),
        ),
    ];

    for result in missing {
        let error = result.expect_err("family must be unavailable");
        assert_eq!(error.code, -32601);
        assert!(!error.message.is_empty());
    }

    let error = services
        .connection(
            &plugin,
            &json!({ "method": "connection/list", "params": {} }),
        )
        .expect_err("connection inventory is not exposed");
    assert_eq!(error.code, -32601);
    assert!(
        error.message.contains("not exposed by this runtime"),
        "{}",
        error.message
    );

    let error =
        call(&services, "listener/unknown", json!({})).expect_err("unknown listener method");
    assert_eq!(error.code, -32601);
}

#[test]
fn event_bridge_forwards_listener_started() {
    let bus = EventBus::new();
    let subscription = bus.subscribe(EventFilter::kinds([EventKind::ListenerStarted]));
    let (sender, receiver) = unbounded();
    let bridge = spawn_event_bridge(receiver, bus);

    let bind: SocketAddr = "127.0.0.1:45999".parse().expect("address");
    sender
        .send(NetEvent::ListenerStarted {
            id: 7,
            bind,
            wire: WireMode::Cooked,
        })
        .expect("publish event");

    let event = subscription
        .recv_timeout(Duration::from_secs(2))
        .expect("forwarded event");
    match event {
        Event::ListenerStarted {
            listener,
            bind,
            wire,
        } => {
            assert_eq!(listener, "7");
            assert_eq!(bind, "127.0.0.1:45999");
            assert_eq!(wire, "cooked");
        }
        other => panic!("unexpected event {other:?}"),
    }

    drop(sender);
    bridge.join().expect("bridge thread exits");
}

/// Fetch one file from a running file server.
fn http_get(url: &str, file: &str) -> String {
    let rest = url.strip_prefix("http://").expect("http url");
    let (authority, route) = rest.split_once('/').expect("route in url");
    let address: SocketAddr = authority.parse().expect("server address");
    let mut stream = TcpStream::connect(address).expect("connect to file server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let request =
        format!("GET /{route}{file} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    response
}

#[test]
fn a_stopped_plugin_releases_its_listener_and_file_server() {
    let project = TempDir::new().expect("tempdir");
    fs::write(project.path().join("secret.txt"), b"classified").expect("file");
    let services = services(&project);
    let plugin = plugin();

    services.plugin_started(&plugin, &[]);

    let started = call(
        &services,
        "listener/start",
        json!({ "bind": "127.0.0.1:0" }),
    )
    .expect("listener start");
    let listener_id = started["id"].as_u64().expect("listener id");
    assert!(
        services
            .listener_service()
            .list()
            .iter()
            .any(|listener| listener.id == listener_id),
        "the listener must run while the plugin is alive"
    );

    let served = call_http(
        &services,
        "http/serve",
        json!({ "root": project.path(), "bind": "127.0.0.1:0", "route": "/dl" }),
    )
    .expect("http serve");
    let url = served["url"].as_str().expect("url").to_owned();
    let authority = url
        .strip_prefix("http://")
        .expect("http url")
        .split_once('/')
        .expect("route in url")
        .0
        .to_owned();
    let response = http_get(&url, "secret.txt");
    assert!(response.contains("classified"), "{response}");

    services.plugin_stopped(&plugin);

    assert!(
        services
            .listener_service()
            .list()
            .iter()
            .all(|listener| listener.state == net::ListenerState::Stopped),
        "a stopped plugin must not keep a listener running"
    );
    let address: SocketAddr = authority.parse().expect("address");
    // The accept loop polls its stop signal, so the port closes a moment after the stop.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut refused = false;
    while Instant::now() < deadline {
        if TcpStream::connect(address).is_err() {
            refused = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        refused,
        "a stopped plugin must not keep serving the project directory"
    );
}

#[test]
fn storage_round_trips_and_persists() {
    let project = TempDir::new().expect("tempdir");
    let adapter = services(&project).with_data_dir(project.path().join("data"));
    let plugin = plugin();

    let empty = adapter
        .storage(&plugin, &json!({ "method": "storage/list", "params": {} }))
        .expect("storage list");
    assert_eq!(empty["keys"], json!([]));

    adapter
        .storage(
            &plugin,
            &json!({ "method": "storage/set", "params": { "key": "scan/target", "value": "10.0.0.1" } }),
        )
        .expect("storage set");
    adapter
        .storage(
            &plugin,
            &json!({ "method": "storage/set", "params": { "key": "scan/port", "value": 443 } }),
        )
        .expect("storage set");

    let value = adapter
        .storage(
            &plugin,
            &json!({ "method": "storage/get", "params": { "key": "scan/target" } }),
        )
        .expect("storage get");
    assert_eq!(value["value"], "10.0.0.1");

    let keys = adapter
        .storage(
            &plugin,
            &json!({ "method": "storage/list", "params": { "prefix": "scan/" } }),
        )
        .expect("storage list");
    assert_eq!(keys["keys"], json!(["scan/port", "scan/target"]));

    // The store survives a new adapter: it lives in the plugin's data directory.
    let reopened = services(&project).with_data_dir(project.path().join("data"));
    let value = reopened
        .storage(
            &plugin,
            &json!({ "method": "storage/get", "params": { "key": "scan/port" } }),
        )
        .expect("storage get");
    assert_eq!(value["value"], 443);

    let removed = reopened
        .storage(
            &plugin,
            &json!({ "method": "storage/delete", "params": { "key": "scan/port" } }),
        )
        .expect("storage delete");
    assert_eq!(removed["removed"], true);

    // Another plugin cannot read the first plugin's store.
    let other = PluginId::new("other.plugin").expect("valid plugin id");
    let value = adapter
        .storage(
            &other,
            &json!({ "method": "storage/get", "params": { "key": "scan/target" } }),
        )
        .expect("storage get");
    assert_eq!(value["value"], json!(null));
}

#[test]
fn a_plugin_starts_lists_and_kills_its_own_processes() {
    let project = TempDir::new().expect("tempdir");
    let services = services(&project);
    let plugin = plugin();

    let started = services
        .process(
            &plugin,
            &json!({ "method": "process/spawn", "params": { "argv": ["/bin/sh", "-c", "cat > /dev/null"] } }),
        )
        .expect("process spawn");
    let id = started["id"].as_u64().expect("process id");
    assert!(started["pid"].as_u64().is_some_and(|pid| pid > 0));

    let listed = services
        .process(&plugin, &json!({ "method": "process/list", "params": {} }))
        .expect("process list");
    let processes = listed["processes"].as_array().expect("process array");
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0]["id"], id);

    // Another plugin may not touch it.
    let other = PluginId::new("other.plugin").expect("valid plugin id");
    let error = services
        .process(
            &other,
            &json!({ "method": "process/kill", "params": { "id": id } }),
        )
        .expect_err("cross-plugin kill");
    assert_eq!(error.code, -32602);

    services
        .process(
            &plugin,
            &json!({ "method": "process/kill", "params": { "id": id } }),
        )
        .expect("process kill");

    let error = services
        .process(
            &plugin,
            &json!({ "method": "process/write", "params": { "id": id, "data": "aGk=" } }),
        )
        .expect_err("write to a dead process");
    assert_eq!(error.code, -32602);
}
