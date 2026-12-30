use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, bounded};
use plugin::{Contribution, PluginId, SidebarItem};
use plugin_host::{
    Confirm, Host, HostConfig, HostError, HostEvent, HostEvents, HostServices, HostUi,
    Notification, OpenPaneRequest, Prompt,
};
use serde_json::{Value, json};

const PLUGIN_ID: &str = "dev.test.fixture";
const COMMAND_ID: &str = "dev.test.fixture.hello";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(label: &str) -> TempDir {
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = env::temp_dir().join(format!(
        "voidterm-plugin-host-{}-{label}-{nanos}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("temp dir");
    TempDir(path)
}

fn manifest(id: &str, mode: &str) -> String {
    format!(
        r#"schema = 1
id = "{id}"
name = "Fixture"
version = "0.1.0"
api = 1
entry = {{ command = ["python3", "main.py"] }}

[env]
FIXTURE_MODE = "{mode}"

[capabilities]
terminal = ["read"]
listeners = true
events = ["listener.accepted"]
"#
    )
}

const PYTHON_FIXTURE: &str = r#"import json
import os
import sys
import time

MODE = os.environ.get("FIXTURE_MODE", "normal")
PLUGIN_ID = os.environ.get("VOIDTERM_PLUGIN_ID", "dev.test.fixture")
LOG = os.path.join(os.getcwd(), "fixture.jsonl")


def log(entry):
    with open(LOG, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry) + "\n")


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def read():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)


request = read()
if request is None:
    sys.exit(1)
send({
    "jsonrpc": "2.0",
    "id": request["id"],
    "result": {
        "protocol": 1,
        "plugin": {"id": PLUGIN_ID, "version": "0.1.0"},
    },
})
initialized = read()
if initialized is None:
    sys.exit(1)
log({"event": "initialized", "method": initialized.get("method")})
log({"event": "pid", "pid": os.getpid()})

if MODE == "hang":
    while True:
        time.sleep(1)

if MODE == "crash":
    time.sleep(0.2)
    sys.exit(0)

if MODE == "silent":
    while True:
        message = read()
        if message is None:
            break
        if message.get("method") == "host/shutdown":
            send({"jsonrpc": "2.0", "id": message["id"], "result": {}})
            break
    sys.exit(0)

if MODE == "deaf":
    # Keep asking, but never read the host's replies again. The host must notice that its
    # answers are no longer being consumed instead of blocking on the pipe forever.
    for index in range(2000):
        send({
            "jsonrpc": "2.0",
            "id": 1000 + index,
            "method": "host/info",
            "params": {},
        })
        time.sleep(0.002)
    while True:
        time.sleep(1)

if MODE == "flood":
    # Outrun the host's dispatch loop with large requests.
    for index in range(300):
        send({
            "jsonrpc": "2.0",
            "id": 2000 + index,
            "method": "terminal/snapshot",
            "params": {"id": index, "pad": "x" * 200000},
        })
    while True:
        time.sleep(1)

if MODE == "events":
    send({
        "jsonrpc": "2.0",
        "id": 300,
        "method": "events/subscribe",
        "params": {"events": ["listener.accepted"]},
    })
    subscribed = read()
    log({"event": "subscribed", "result": subscribed.get("result"), "error": subscribed.get("error")})
    send({
        "jsonrpc": "2.0",
        "id": 301,
        "method": "events/subscribe",
        "params": {"events": ["terminal.output.line"]},
    })
    refused = read()
    log({"event": "refused", "error": refused.get("error")})

if MODE == "panes":
    # Open a pane, then try to close a pane this plugin does not own.
    send({
        "jsonrpc": "2.0",
        "id": 200,
        "method": "ui/openPane",
        "params": {"paneType": "log", "title": "Log"},
    })
    opened = read()
    log({"event": "opened", "pane": opened.get("result")})
    send({
        "jsonrpc": "2.0",
        "id": 201,
        "method": "ui/closePane",
        "params": {"pane": "someone-else.pane"},
    })
    closed = read()
    log({"event": "foreign_close", "error": closed.get("error")})

send({
    "jsonrpc": "2.0",
    "id": 101,
    "method": "ui/registerCommand",
    "params": {"id": "dev.test.fixture.hello", "title": "Hello"},
})
send({
    "jsonrpc": "2.0",
    "id": 102,
    "method": "listener/start",
    "params": {"bind": "127.0.0.1:0"},
})
send({
    "jsonrpc": "2.0",
    "id": 103,
    "method": "process/spawn",
    "params": {"argv": ["true"]},
})

while True:
    message = read()
    if message is None:
        break
    if MODE == "victim" and message.get("method") == "command/invoke":
        log({"host_request_id": message["id"]})
        time.sleep(0.5)
        send({"jsonrpc": "2.0", "id": message["id"], "result": {"legit": True}})
    if MODE == "forger" and message.get("method") == "forge/respond":
        forged = message["params"]["id"]
        log({"event": "forged", "id": forged})
        send({"jsonrpc": "2.0", "id": forged, "result": "forged"})
    if "id" in message:
        log({
            "response_id": message["id"],
            "result": message.get("result"),
            "error": message.get("error"),
        })
    if message.get("method", "").startswith("event/"):
        log({
            "event_method": message["method"],
            "event_params": message.get("params"),
        })
    if message.get("method") == "host/shutdown":
        send({"jsonrpc": "2.0", "id": message["id"], "result": {}})
        break
"#;

#[derive(Default)]
struct FakeUi {
    contributions: Mutex<Vec<(PluginId, Contribution)>>,
    removed: Mutex<Vec<PluginId>>,
    panes: Mutex<Vec<OpenPaneRequest>>,
    closed_panes: Mutex<Vec<String>>,
    invalidated: Mutex<Vec<String>>,
    notifications: Mutex<Vec<Notification>>,
}

impl FakeUi {
    fn has_command(&self, id: &str) -> bool {
        self.contributions
            .lock()
            .expect("contributions")
            .iter()
            .any(|(_, contribution)| {
                matches!(contribution, Contribution::Command(command) if command.id.as_str() == id)
            })
    }
}

impl HostUi for FakeUi {
    fn register_contribution(&self, plugin: &PluginId, contribution: Contribution) {
        self.contributions
            .lock()
            .expect("contributions")
            .push((plugin.clone(), contribution));
    }

    fn remove_plugin(&self, plugin: &PluginId) {
        self.contributions
            .lock()
            .expect("contributions")
            .retain(|(owner, _)| owner != plugin);
        self.removed.lock().expect("removed").push(plugin.clone());
    }

    fn update_sidebar_item(&self, plugin: &PluginId, item: SidebarItem) {
        self.contributions
            .lock()
            .expect("contributions")
            .push((plugin.clone(), Contribution::SidebarItem(item)));
    }

    fn open_pane(&self, _plugin: &PluginId, request: OpenPaneRequest) -> Result<String, String> {
        self.panes.lock().expect("panes").push(request);
        Ok("pane-1".to_owned())
    }

    fn close_pane(&self, _plugin: &PluginId, pane: &str) {
        self.closed_panes
            .lock()
            .expect("closed panes")
            .push(pane.to_owned());
    }

    fn focus_pane(&self, _plugin: &PluginId, _pane: &str) {}

    fn invalidate_pane(&self, _plugin: &PluginId, pane: &str) {
        self.invalidated
            .lock()
            .expect("invalidated")
            .push(pane.to_owned());
    }

    fn notify(&self, _plugin: &PluginId, notification: Notification) {
        self.notifications
            .lock()
            .expect("notifications")
            .push(notification);
    }

    fn confirm(&self, _plugin: &PluginId, _confirm: Confirm) -> bool {
        true
    }

    fn prompt(&self, _plugin: &PluginId, _prompt: Prompt) -> Option<Value> {
        Some(json!({ "value": "ok" }))
    }
}

#[derive(Default)]
struct FakeServices {
    calls: Mutex<Vec<(String, String)>>,
    /// When set, `terminal` calls block until a token arrives.
    gate: Mutex<Option<crossbeam_channel::Receiver<()>>>,
}

impl FakeServices {
    fn record(&self, family: &str, plugin: &PluginId) {
        self.calls
            .lock()
            .expect("calls")
            .push((family.to_owned(), plugin.to_string()));
    }

    fn called(&self, family: &str) -> bool {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .any(|(name, _)| name == family)
    }
}

impl HostServices for FakeServices {
    fn plugin_started(&self, plugin: &PluginId, tools: &[plugin::ToolSpec]) {
        self.calls
            .lock()
            .expect("calls")
            .push((format!("started:{}", tools.len()), plugin.to_string()));
    }

    fn plugin_stopped(&self, plugin: &PluginId) {
        self.calls
            .lock()
            .expect("calls")
            .push(("stopped".to_owned(), plugin.to_string()));
    }

    fn terminal(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("terminal", plugin);
        let gate = self.gate.lock().expect("gate").clone();
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(Duration::from_secs(30));
        }
        Ok(json!({}))
    }

    fn session_create(
        &self,
        plugin: &PluginId,
        _params: &Value,
    ) -> Result<Value, plugin::RpcError> {
        self.record("session_create", plugin);
        Ok(json!({ "id": "s1" }))
    }

    fn listener(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("listener", plugin);
        Ok(json!({ "id": "l1" }))
    }

    fn connection(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("connection", plugin);
        Ok(json!({}))
    }

    fn transfer(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("transfer", plugin);
        Ok(json!({}))
    }

    fn tool(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("tool", plugin);
        Ok(json!({}))
    }

    fn http(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("http", plugin);
        Ok(json!({}))
    }

    fn process(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("process", plugin);
        Ok(json!({}))
    }

    fn notes(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("notes", plugin);
        Ok(json!({}))
    }

    fn clipboard(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("clipboard", plugin);
        Ok(json!({}))
    }

    fn storage(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("storage", plugin);
        Ok(json!({}))
    }

    fn variables(&self, plugin: &PluginId, _params: &Value) -> Result<Value, plugin::RpcError> {
        self.record("variables", plugin);
        Ok(json!({}))
    }
}

/// An event source the test drives by hand.
#[derive(Default)]
struct FakeEvents {
    next_id: AtomicU64,
    subscriptions: Mutex<Vec<(u64, PluginId, Vec<String>)>>,
    notifiers: Mutex<Vec<(u64, PluginId, Arc<plugin_host::EventNotifier>)>>,
}

impl FakeEvents {
    /// Deliver one event to every subscription that asked for it.
    fn publish(&self, plugin: &PluginId, method: &str, payload: Value) {
        let notifiers = self.notifiers.lock().expect("notifiers");
        for (id, owner, notifier) in notifiers.iter() {
            if owner != plugin {
                continue;
            }
            let _ = id;
            notifier(plugin, method, payload.clone());
        }
    }

    /// The event kinds a plugin subscribed to.
    fn kinds(&self, plugin: &PluginId) -> Vec<String> {
        self.subscriptions
            .lock()
            .expect("subscriptions")
            .iter()
            .find(|(_, owner, _)| owner == plugin)
            .map(|(_, _, kinds)| kinds.clone())
            .unwrap_or_default()
    }
}

impl HostEvents for FakeEvents {
    fn subscribe(
        &self,
        plugin: &PluginId,
        kinds: &[String],
        _filter: Option<&str>,
        notify: plugin_host::EventNotifier,
    ) -> Result<u64, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.subscriptions.lock().expect("subscriptions").push((
            id,
            plugin.clone(),
            kinds.to_vec(),
        ));
        self.notifiers
            .lock()
            .expect("notifiers")
            .push((id, plugin.clone(), Arc::from(notify)));
        Ok(id)
    }

    fn unsubscribe(&self, plugin: &PluginId, id: u64) -> Result<(), String> {
        let mut subscriptions = self.subscriptions.lock().expect("subscriptions");
        let Some(owner) = subscriptions
            .iter()
            .find(|(entry, _, _)| *entry == id)
            .map(|(_, owner, _)| owner.clone())
        else {
            return Err("unknown subscription".to_owned());
        };
        if &owner != plugin {
            return Err("the subscription belongs to another plugin".to_owned());
        }
        subscriptions.retain(|(entry, _, _)| *entry != id);
        drop(subscriptions);
        self.notifiers
            .lock()
            .expect("notifiers")
            .retain(|(entry, _, _)| *entry != id);
        Ok(())
    }
}

struct Harness {
    _temp: TempDir,
    plugin_dir: PathBuf,
    plugin_id: PluginId,
    config: HostConfig,
    events: Receiver<HostEvent>,
    event_source: Arc<FakeEvents>,
    ui: Arc<FakeUi>,
    services: Arc<FakeServices>,
}

impl Harness {
    fn new(label: &str, mode: &str) -> Self {
        let temp = temp_dir(label);
        let root = temp.0.clone();
        let plugins = root.join("plugins");
        let plugin_dir = plugins.join(PLUGIN_ID);
        fs::create_dir_all(&plugin_dir).expect("plugin dir");
        fs::write(plugin_dir.join("plugin.toml"), manifest(PLUGIN_ID, mode)).expect("manifest");
        fs::write(plugin_dir.join("main.py"), PYTHON_FIXTURE).expect("fixture");

        let mut config = HostConfig::new(None, None, "0.1.0");
        config.plugins_dir = plugins;
        config.state_path = root.join("plugins.toml");
        config.audit_path = root.join("logs").join("audit.jsonl");
        config.log_dir = root.join("logs").join("plugins");
        config.auto_restart = false;
        let (sender, receiver) = bounded(256);
        config.events = sender;
        let event_source = Arc::new(FakeEvents::default());
        config.event_source = Some(event_source.clone());

        Self {
            _temp: temp,
            plugin_dir,
            plugin_id: PluginId::new(PLUGIN_ID).expect("plugin id"),
            config,
            events: receiver,
            event_source,
            ui: Arc::new(FakeUi::default()),
            services: Arc::new(FakeServices::default()),
        }
    }

    fn host(&self) -> Host {
        let ui: Arc<dyn HostUi> = self.ui.clone();
        let services: Arc<dyn HostServices> = self.services.clone();
        Host::new(self.config.clone(), ui, services).expect("host")
    }

    fn approve(&self, host: &Host) -> plugin::InstalledPlugin {
        let discovery = host.discover();
        let plugin = discovery
            .plugins
            .into_iter()
            .find(|plugin| plugin.id == self.plugin_id)
            .expect("fixture discovered");
        assert!(!plugin.is_approved(), "fixture must start unapproved");
        host.approve(&plugin, "2026-12-11T18:00:00Z".to_owned())
            .expect("approve");
        plugin
    }

    fn log_path(&self) -> PathBuf {
        self.plugin_dir.join("fixture.jsonl")
    }

    /// Make `terminal` service calls block until the returned token is sent.
    fn block_terminal_calls(&self, gate: crossbeam_channel::Receiver<()>) {
        *self.services.gate.lock().expect("gate") = Some(gate);
    }
}

/// The reason of the first crash event, or a panic when none arrives.
fn wait_for_crash(harness: &Harness) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match harness.events.recv_timeout(Duration::from_millis(200)) {
            Ok(HostEvent::Crashed { reason, .. }) => return reason,
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    panic!("timed out waiting for a crash event");
}

struct MultiHarness {
    _temp: TempDir,
    plugins_dir: PathBuf,
    ids: Vec<PluginId>,
    config: HostConfig,
    _events: Receiver<HostEvent>,
    ui: Arc<FakeUi>,
    services: Arc<FakeServices>,
}

impl MultiHarness {
    fn new(label: &str, specs: &[(&str, &str)]) -> Self {
        let temp = temp_dir(label);
        let root = temp.0.clone();
        let plugins_dir = root.join("plugins");
        for (id, mode) in specs {
            let plugin_dir = plugins_dir.join(id);
            fs::create_dir_all(&plugin_dir).expect("plugin dir");
            fs::write(plugin_dir.join("plugin.toml"), manifest(id, mode)).expect("manifest");
            fs::write(plugin_dir.join("main.py"), PYTHON_FIXTURE).expect("fixture");
        }

        let mut config = HostConfig::new(None, None, "0.1.0");
        config.plugins_dir = plugins_dir.clone();
        config.state_path = root.join("plugins.toml");
        config.audit_path = root.join("logs").join("audit.jsonl");
        config.log_dir = root.join("logs").join("plugins");
        config.auto_restart = false;
        let (sender, receiver) = bounded(256);
        config.events = sender;

        Self {
            _temp: temp,
            plugins_dir,
            ids: specs
                .iter()
                .map(|(id, _)| PluginId::new(*id).expect("plugin id"))
                .collect(),
            config,
            _events: receiver,
            ui: Arc::new(FakeUi::default()),
            services: Arc::new(FakeServices::default()),
        }
    }

    fn host(&self) -> Host {
        let ui: Arc<dyn HostUi> = self.ui.clone();
        let services: Arc<dyn HostServices> = self.services.clone();
        Host::new(self.config.clone(), ui, services).expect("host")
    }

    fn plugin_id(&self, id: &str) -> PluginId {
        self.ids
            .iter()
            .find(|plugin| plugin.as_str() == id)
            .cloned()
            .expect("plugin id")
    }

    fn approve(&self, host: &Host, id: &PluginId) {
        let plugin = host
            .discover()
            .plugins
            .into_iter()
            .find(|plugin| &plugin.id == id)
            .expect("fixture discovered");
        host.approve(&plugin, "2026-12-11T18:00:00Z".to_owned())
            .expect("approve");
    }

    fn log_path(&self, id: &PluginId) -> PathBuf {
        self.plugins_dir.join(id.as_str()).join("fixture.jsonl")
    }
}

fn fixture_log(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn response(log: &[Value], id: u64) -> Option<Value> {
    log.iter()
        .find(|entry| entry.get("response_id").and_then(Value::as_u64) == Some(id))
        .cloned()
}

fn wait_until(mut condition: impl FnMut() -> bool, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {label}");
}

fn wait_for_responses(harness: &Harness) {
    wait_until(
        || {
            let log = fixture_log(&harness.log_path());
            response(&log, 101).is_some()
                && response(&log, 102).is_some()
                && response(&log, 103).is_some()
        },
        "fixture responses",
    );
}

#[test]
fn discovery_and_approval_bind_the_fingerprint() {
    let harness = Harness::new("approval", "normal");
    let host = harness.host();
    let discovery = host.discover();
    assert_eq!(discovery.plugins.len(), 1);
    let plugin = &discovery.plugins[0];
    assert_eq!(plugin.id, harness.plugin_id);
    assert!(!plugin.is_approved());
    assert!(plugin.approved_fingerprint().is_none());

    host.approve(plugin, "2026-12-11T18:00:00Z".to_owned())
        .expect("approve");
    let approved = host
        .discover()
        .plugins
        .into_iter()
        .find(|plugin| plugin.id == harness.plugin_id)
        .expect("plugin");
    assert!(approved.is_approved());
    let fingerprint = approved.fingerprint().expect("fingerprint");
    assert_eq!(approved.approved_fingerprint(), Some(fingerprint));
    assert_eq!(
        approved.state.approved_at.as_deref(),
        Some("2026-12-11T18:00:00Z")
    );

    let manifest_path = harness.plugin_dir.join("plugin.toml");
    let text = fs::read_to_string(&manifest_path).expect("manifest");
    fs::write(&manifest_path, format!("{text}\n# changed\n")).expect("change manifest");
    let changed = host
        .discover()
        .plugins
        .into_iter()
        .find(|plugin| plugin.id == harness.plugin_id)
        .expect("plugin");
    assert!(!changed.is_approved());
    assert!(matches!(
        host.start(&harness.plugin_id),
        Err(HostError::NotApproved(id)) if id == harness.plugin_id
    ));
}

#[test]
fn handshake_registers_contributions_and_routes_services() {
    let harness = Harness::new("handshake", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    assert!(host.is_running(&harness.plugin_id));

    wait_until(
        || harness.ui.has_command(COMMAND_ID),
        "command contribution",
    );
    wait_for_responses(&harness);

    let log = fixture_log(&harness.log_path());
    let registered = response(&log, 101).expect("registration response");
    assert!(
        registered["error"].is_null(),
        "registration failed: {registered}"
    );
    assert!(registered["result"].is_object());
    let listener = response(&log, 102).expect("listener response");
    assert_eq!(listener["result"]["id"], "l1");
    assert!(harness.services.called("listener"));

    let contributions = host.contributions();
    assert!(contributions.iter().any(|(plugin, contribution)| {
        plugin == &harness.plugin_id
            && matches!(contribution, Contribution::Command(command) if command.id.as_str() == COMMAND_ID)
    }));

    host.stop(&harness.plugin_id).expect("stop");
}

#[test]
fn event_notification_reaches_the_plugin() {
    let harness = Harness::new("event", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    host.notify(
        &harness.plugin_id,
        "event/listener.accepted",
        json!({ "listener": "l1", "connection": "c1" }),
    )
    .expect("notify event");
    wait_until(
        || {
            fixture_log(&harness.log_path()).iter().any(|entry| {
                entry.get("event_method").and_then(Value::as_str) == Some("event/listener.accepted")
            })
        },
        "event notification",
    );
    let event = fixture_log(&harness.log_path())
        .into_iter()
        .find(|entry| {
            entry.get("event_method").and_then(Value::as_str) == Some("event/listener.accepted")
        })
        .expect("event entry");
    assert_eq!(event["event_params"]["listener"], "l1");
    assert_eq!(event["event_params"]["connection"], "c1");

    host.stop(&harness.plugin_id).expect("stop");
}

#[test]
fn denies_an_ungranted_capability() {
    let harness = Harness::new("denial", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    wait_for_responses(&harness);

    let log = fixture_log(&harness.log_path());
    let denied = response(&log, 103).expect("process response");
    assert_eq!(denied["error"]["code"], -32001);
    assert_eq!(denied["error"]["data"]["capability"], "process");
    assert!(!harness.services.called("process"));
    assert!(harness.services.called("listener"));

    host.stop(&harness.plugin_id).expect("stop");
}

#[test]
fn request_times_out_without_blocking_the_caller() {
    let harness = Harness::new("timeout", "silent");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    let started = Instant::now();
    let error = host
        .request(
            &harness.plugin_id,
            "command/invoke",
            json!({}),
            Duration::from_millis(150),
        )
        .expect_err("request must time out");
    assert_eq!(error.code, -32002);
    assert!(started.elapsed() < Duration::from_secs(2));

    host.stop(&harness.plugin_id).expect("stop");
}

#[test]
fn crash_marks_the_plugin_stopped_and_emits_an_event() {
    let harness = Harness::new("crash", "crash");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    wait_until(|| !host.is_running(&harness.plugin_id), "plugin crash");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut crashed = false;
    while Instant::now() < deadline {
        match harness.events.recv_timeout(Duration::from_millis(100)) {
            Ok(HostEvent::Crashed { plugin, .. }) if plugin == harness.plugin_id => {
                crashed = true;
                break;
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("event channel disconnected"),
        }
    }
    assert!(crashed, "crash event was not emitted");
    let error = host
        .request(
            &harness.plugin_id,
            "view/render",
            json!({}),
            Duration::from_millis(50),
        )
        .expect_err("crashed plugin cannot serve requests");
    assert!(error.message.contains("not running"), "{error:?}");
}

#[test]
fn stop_removes_contributions() {
    let harness = Harness::new("stop", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    wait_until(
        || harness.ui.has_command(COMMAND_ID),
        "command contribution",
    );
    assert!(!host.contributions().is_empty());

    host.stop(&harness.plugin_id).expect("stop");
    assert!(!host.is_running(&harness.plugin_id));
    assert!(!harness.ui.has_command(COMMAND_ID));
    assert!(host.contributions().is_empty());
    assert!(
        harness
            .ui
            .removed
            .lock()
            .expect("removed")
            .iter()
            .any(|plugin| plugin == &harness.plugin_id)
    );
}

#[test]
fn disabled_plugin_is_rejected_before_spawn() {
    let harness = Harness::new("disabled", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.set_enabled(&harness.plugin_id, false)
        .expect("disable plugin");

    let error = host.start(&harness.plugin_id).expect_err("disabled plugin");
    assert!(matches!(
        error,
        HostError::Disabled(id) if id == harness.plugin_id
    ));
    assert!(!host.is_running(&harness.plugin_id));
}

#[test]
fn forged_cross_plugin_response_is_ignored() {
    let harness = MultiHarness::new(
        "forge",
        &[("dev.test.victim", "victim"), ("dev.test.forger", "forger")],
    );
    let host = harness.host();
    let victim = harness.plugin_id("dev.test.victim");
    let forger = harness.plugin_id("dev.test.forger");
    harness.approve(&host, &victim);
    harness.approve(&host, &forger);
    host.start(&victim).expect("victim start");
    host.start(&forger).expect("forger start");

    let result = thread::scope(|scope| {
        let request = scope
            .spawn(|| host.request(&victim, "command/invoke", json!({}), Duration::from_secs(5)));
        let log_path = harness.log_path(&victim);
        wait_until(
            || {
                fixture_log(&log_path)
                    .iter()
                    .any(|entry| entry.get("host_request_id").is_some())
            },
            "victim host request",
        );
        let forged_id = fixture_log(&log_path)
            .iter()
            .find_map(|entry| entry.get("host_request_id").cloned())
            .expect("host request id");
        host.notify(&forger, "forge/respond", json!({ "id": forged_id }))
            .expect("send forged response");
        request
            .join()
            .expect("request thread")
            .expect("legit response")
    });
    assert_eq!(result["legit"], true, "{result}");

    host.stop(&victim).expect("victim stop");
    host.stop(&forger).expect("forger stop");
}

#[test]
fn shutdown_reaps_a_hung_plugin_process() {
    let harness = Harness::new("shutdown", "hang");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    let log_path = harness.log_path();
    wait_until(
        || {
            fixture_log(&log_path)
                .iter()
                .any(|entry| entry.get("pid").and_then(Value::as_u64).is_some())
        },
        "fixture pid",
    );
    let pid = fixture_log(&log_path)
        .iter()
        .find_map(|entry| entry.get("pid").and_then(Value::as_u64))
        .expect("pid");
    let process = PathBuf::from(format!("/proc/{pid}"));
    assert!(process.exists(), "fixture process {pid} should be alive");

    drop(host);

    wait_until(|| !process.exists(), &format!("process {pid} to be reaped"));
}

#[test]
fn a_plugin_that_stops_reading_its_input_is_killed_without_blocking_the_host() {
    let harness = Harness::new("deaf", "deaf");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    let reason = wait_for_crash(&harness);
    assert!(
        reason.contains("not reading"),
        "unexpected crash reason: {reason}"
    );
    assert!(
        !host.is_running(&harness.plugin_id),
        "the unresponsive plugin must be stopped"
    );

    // A request to the dead plugin fails instead of hanging.
    let result = host.request(
        &harness.plugin_id,
        "host/info",
        json!({}),
        Duration::from_secs(2),
    );
    assert!(result.is_err(), "a dead plugin must not answer");

    // Stopping must return promptly even though the plugin never drained its input.
    let (sender, receiver) = crossbeam_channel::bounded(1);
    let id = harness.plugin_id.clone();
    thread::spawn(move || {
        let _ = sender.send(host.stop(&id));
    });
    let stopped = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("stop must not block");
    assert!(
        matches!(stopped, Ok(()) | Err(HostError::NotRunning(_))),
        "unexpected stop result: {stopped:?}"
    );
}

#[test]
fn a_plugin_that_floods_the_host_is_killed_instead_of_growing_the_queue() {
    let harness = Harness::new("flood", "flood");
    let (gate_sender, gate_receiver) = crossbeam_channel::bounded::<()>(1);
    harness.block_terminal_calls(gate_receiver);
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    let reason = wait_for_crash(&harness);
    assert!(
        reason.contains("flood"),
        "unexpected crash reason: {reason}"
    );
    assert!(
        !host.is_running(&harness.plugin_id),
        "the flooding plugin must be stopped"
    );

    // Release the blocked service call so the worker thread can finish.
    let _ = gate_sender.send(());
}

#[test]
fn the_service_layer_hears_about_the_plugin_lifecycle() {
    let harness = Harness::new("lifecycle", "normal");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    wait_until(
        || harness.services.called("started:0"),
        "plugin_started on the service layer",
    );

    host.stop(&harness.plugin_id).expect("stop");
    wait_until(
        || harness.services.called("stopped"),
        "plugin_stopped on the service layer",
    );
}

#[test]
fn a_crashed_plugin_releases_its_service_resources() {
    let harness = Harness::new("crash-lifecycle", "crash");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");
    wait_until(
        || harness.services.called("stopped"),
        "plugin_stopped after a crash",
    );
}

#[test]
fn enabling_a_project_local_plugin_does_not_touch_the_global_one() {
    let temp = temp_dir("project-local");
    let root = temp.0.clone();
    let plugins = root.join("plugins");
    let project = root.join("project");
    let project_plugins = project.join(".voidterm").join("plugins");
    for dir in [plugins.join(PLUGIN_ID), project_plugins.join(PLUGIN_ID)] {
        fs::create_dir_all(&dir).expect("plugin dir");
        fs::write(dir.join("plugin.toml"), manifest(PLUGIN_ID, "normal")).expect("manifest");
        fs::write(dir.join("main.py"), PYTHON_FIXTURE).expect("fixture");
    }

    let mut config = HostConfig::new(Some(project.clone()), None, "0.1.0");
    config.plugins_dir = plugins;
    config.state_path = root.join("plugins.toml");
    config.audit_path = root.join("logs").join("audit.jsonl");
    config.log_dir = root.join("logs").join("plugins");
    config.auto_restart = false;
    let (sender, _receiver) = bounded(256);
    config.events = sender;
    let ui: Arc<dyn HostUi> = Arc::new(FakeUi::default());
    let services: Arc<dyn HostServices> = Arc::new(FakeServices::default());
    let host = Host::new(config, ui, services).expect("host");

    let id = PluginId::new(PLUGIN_ID).expect("plugin id");
    host.set_enabled(&id, true).expect("enable");

    let state = plugin::install::load_state_from(&root.join("plugins.toml")).expect("state file");
    let keys: Vec<&String> = state.plugins.keys().collect();
    let project_key = format!("{PLUGIN_ID}@{}", project.display());
    assert!(
        state.plugins.contains_key(&project_key),
        "the project-local state key must carry the flag: {keys:?}"
    );
    assert!(
        !state
            .plugins
            .get(PLUGIN_ID)
            .is_some_and(|entry| entry.enabled),
        "the global package must not be enabled: {keys:?}"
    );
}

#[test]
fn a_plugin_cannot_act_on_a_pane_it_does_not_own() {
    let harness = Harness::new("panes", "panes");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    wait_until(
        || {
            fixture_log(&harness.log_path())
                .iter()
                .any(|entry| entry.get("event").and_then(Value::as_str) == Some("foreign_close"))
        },
        "foreign close attempt",
    );

    let entry = fixture_log(&harness.log_path())
        .into_iter()
        .find(|entry| entry.get("event").and_then(Value::as_str) == Some("foreign_close"))
        .expect("foreign close entry");
    let code = entry["error"]["code"].as_i64().expect("error code");
    assert_eq!(code, -32602, "{entry}");

    // The host never asked the UI to close a pane the plugin does not own.
    assert!(
        harness
            .ui
            .closed_panes
            .lock()
            .expect("closed panes")
            .is_empty(),
        "the UI must not be asked to close a foreign pane"
    );
}

#[test]
fn a_subscribed_plugin_receives_the_events_it_declared() {
    let harness = Harness::new("events", "events");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    wait_until(
        || {
            fixture_log(&harness.log_path())
                .iter()
                .any(|entry| entry.get("event").and_then(Value::as_str) == Some("subscribed"))
        },
        "the plugin subscription",
    );
    let subscribed = fixture_log(&harness.log_path())
        .into_iter()
        .find(|entry| entry.get("event").and_then(Value::as_str) == Some("subscribed"))
        .expect("subscription entry");
    assert!(
        subscribed["error"].is_null(),
        "the subscription failed: {subscribed}"
    );
    assert_eq!(
        harness.event_source.kinds(&harness.plugin_id),
        vec!["listener.accepted".to_owned()]
    );

    harness.event_source.publish(
        &harness.plugin_id,
        "event/listener.accepted",
        json!({ "listener": "l1" }),
    );

    wait_until(
        || {
            fixture_log(&harness.log_path()).iter().any(|entry| {
                entry.get("event_method").and_then(Value::as_str) == Some("event/listener.accepted")
            })
        },
        "the event notification",
    );
}

#[test]
fn a_plugin_cannot_subscribe_to_an_event_it_did_not_declare() {
    let harness = Harness::new("events-denied", "events");
    let host = harness.host();
    harness.approve(&host);
    host.start(&harness.plugin_id).expect("start");

    wait_until(
        || {
            fixture_log(&harness.log_path())
                .iter()
                .any(|entry| entry.get("event").and_then(Value::as_str) == Some("subscribed"))
        },
        "the plugin subscription",
    );
    let subscribed = fixture_log(&harness.log_path())
        .into_iter()
        .find(|entry| entry.get("event").and_then(Value::as_str) == Some("subscribed"))
        .expect("subscription entry");
    assert!(
        subscribed["error"].is_null(),
        "the subscription failed: {subscribed}"
    );
    // The plugin declared `listener.accepted`; anything else is refused by the host.
    assert_eq!(
        harness.event_source.kinds(&harness.plugin_id),
        vec!["listener.accepted".to_owned()]
    );

    wait_until(
        || {
            fixture_log(&harness.log_path())
                .iter()
                .any(|entry| entry.get("event").and_then(Value::as_str) == Some("refused"))
        },
        "the refused subscription",
    );
    let refused = fixture_log(&harness.log_path())
        .into_iter()
        .find(|entry| entry.get("event").and_then(Value::as_str) == Some("refused"))
        .expect("refused entry");
    assert_eq!(refused["error"]["code"].as_i64(), Some(-32602), "{refused}");
}
