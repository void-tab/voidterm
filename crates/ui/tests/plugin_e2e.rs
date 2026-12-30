//! End-to-end test: the real host supervises a real Python plugin, the real UI bridge
//! receives its contribution, and the real runtime services accept its listener request.
//!
//! The fixture logs nothing and talks only the JSON-RPC protocol over stdio.

use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, mpsc::Receiver},
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::bounded;
use plugin::{Contribution, PluginId};
use plugin_host::{Host, HostConfig, HostEvent, HostServices, HostUi};
use plugin_runtime::{CurlFetcher, RuntimeServices};
use ui::plugin_ui::{PluginUiBridge, UiCommand};

const PLUGIN_ID: &str = "dev.test.e2e";
const COMMAND_ID: &str = "dev.test.e2e.run";
const WAIT: Duration = Duration::from_secs(5);

fn assert_python_available() {
    let output = Command::new("python3")
        .arg("--version")
        .output()
        .unwrap_or_else(|error| {
            panic!("this test requires python3 on PATH and it could not be executed: {error}")
        });
    assert!(
        output.status.success(),
        "this test requires python3 on PATH; `python3 --version` failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn manifest() -> String {
    format!(
        r#"schema = 1
id = "{PLUGIN_ID}"
name = "E2E"
version = "0.1.0"
api = 1
entry = {{ command = ["python3", "main.py"] }}

[capabilities]
listeners = true
terminal = ["read"]
tools = true

[[tools]]
id = "scanner"
name = "scanner"
version = "1.0.0"
platform = "any"
kind = "binary"
url = "https://example.invalid/scanner"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
size = 1
"#
    )
}

fn wait_for_command(receiver: &Receiver<UiCommand>) -> (PluginId, plugin::CommandContribution) {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(UiCommand::RegisterContribution {
                plugin,
                contribution,
            }) => {
                if let Contribution::Command(command) = contribution
                    && command.id.as_str() == COMMAND_ID
                {
                    return (plugin, command);
                }
            }
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                panic!("plugin UI bridge disconnected before registering {COMMAND_ID}")
            }
        }
    }
    panic!("timed out waiting for the plugin to register {COMMAND_ID}");
}

fn wait_for_remove(receiver: &Receiver<UiCommand>) -> PluginId {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(UiCommand::RemovePlugin { plugin }) => return plugin,
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                panic!("plugin UI bridge disconnected before removing the plugin")
            }
        }
    }
    panic!("timed out waiting for the plugin removal command");
}

fn wait_for_listener(services: &RuntimeServices) {
    let deadline = Instant::now() + WAIT;
    loop {
        let listeners = services.listener_service().list();
        if listeners.len() == 1 {
            let listener = &listeners[0];
            assert_ne!(
                listener.bind.port(),
                0,
                "listener must bind an ephemeral port"
            );
            return;
        }
        if Instant::now() >= deadline {
            panic!(
                "timed out waiting for the plugin listener; listeners = {}",
                listeners.len()
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn write_plugin(root: &Path) {
    let plugins = root.join("plugins");
    let plugin_dir = plugins.join(PLUGIN_ID);
    fs::create_dir_all(&plugin_dir).expect("plugin directory");
    fs::write(plugin_dir.join("plugin.toml"), manifest()).expect("plugin manifest");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/e2e_plugin.py");
    fs::copy(&fixture, plugin_dir.join("main.py")).expect("copy e2e fixture");
}

#[test]
fn real_plugin_registers_contribution_and_listener() {
    assert_python_available();

    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path();
    write_plugin(root);

    let project = root.join("project");
    fs::create_dir_all(&project).expect("project root");
    let plugins_dir = root.join("plugins");

    let mut config = HostConfig::new(
        Some(project.clone()),
        Some("E2E Project".to_owned()),
        "0.1.0",
    );
    config.plugins_dir = plugins_dir;
    config.state_path = root.join("plugins.toml");
    config.audit_path = root.join("logs").join("audit.jsonl");
    config.log_dir = root.join("logs").join("plugins");
    config.auto_restart = false;
    let (events, _event_receiver) = bounded::<HostEvent>(256);
    config.events = events;

    let (bridge, ui_receiver) = PluginUiBridge::new(32);
    let (net_events, _net_event_receiver) = crossbeam_channel::unbounded();
    let services = Arc::new(RuntimeServices::new(
        Some(project),
        net_events,
        root.join("toolcache"),
        Arc::new(CurlFetcher),
    ));

    let ui: Arc<dyn HostUi> = bridge;
    let host_services: Arc<dyn plugin_host::HostServices> =
        services.clone() as Arc<dyn plugin_host::HostServices>;
    let host = Host::new(config, ui, host_services).expect("build host");

    let plugin_id = PluginId::new(PLUGIN_ID).expect("plugin id");
    let discovery = host.discover();
    let installed = discovery
        .plugins
        .iter()
        .find(|plugin| plugin.id == plugin_id)
        .expect("fixture plugin discovered")
        .clone();
    host.approve(&installed, "test".to_owned())
        .expect("approve fixture plugin");
    host.start(&plugin_id).expect("start fixture plugin");
    assert!(
        host.is_running(&plugin_id),
        "plugin must be running after start"
    );

    let (registered_plugin, command) = wait_for_command(&ui_receiver);
    assert_eq!(registered_plugin, plugin_id);
    assert_eq!(command.title, "Run E2E");
    assert_eq!(command.category.as_deref(), Some("Test"));

    wait_for_listener(&services);

    // The tools the manifest declared reach the service layer when the plugin starts.
    let listed = services
        .tool(
            &plugin_id,
            &serde_json::json!({ "method": "tool/list", "params": {} }),
        )
        .expect("tool list");
    let tools = listed["tools"].as_array().expect("tool array");
    assert_eq!(tools.len(), 1, "{listed}");
    assert_eq!(tools[0]["id"], "scanner");
    assert_eq!(tools[0]["version"], "1.0.0");

    host.stop(&plugin_id).expect("stop fixture plugin");
    assert!(
        !host.is_running(&plugin_id),
        "plugin must not be running after stop"
    );
    let removed = wait_for_remove(&ui_receiver);
    assert_eq!(removed, plugin_id);

    host.shutdown().expect("shutdown host");
}
