//! The application-side plugin services: the plumbing between a plugin call and the window.

use std::{sync::Arc, thread, time::Duration};

use plugin::PluginId;
use plugin_host::HostServices;
use plugin_runtime::RuntimeServices;
use serde_json::json;
use ui::plugin_services::AppServices;
use ui::plugin_ui::{PluginUiBridge, Receiver, UiCommand};

fn services() -> (Arc<AppServices>, Receiver<UiCommand>) {
    let (bridge, commands) = PluginUiBridge::new(16);
    let (events, _receiver) = crossbeam_channel::unbounded();
    let runtime = Arc::new(RuntimeServices::new(
        None,
        events,
        std::env::temp_dir().join("voidterm-plugin-services-test"),
        Arc::new(plugin_runtime::CurlFetcher),
    ));
    let variables = Arc::new(ui::variables::VariableStore::open(None));
    let services = Arc::new(AppServices::new(
        runtime,
        bridge,
        crossbeam_channel::unbounded().0,
        variables,
    ));
    (services, commands)
}

fn plugin() -> PluginId {
    PluginId::new("dev.test.services").expect("plugin id")
}

#[test]
fn the_terminal_family_reaches_the_window() {
    let (services, commands) = services();
    let window = thread::spawn(move || {
        // The window answers the bridge's commands.
        while let Ok(command) = commands.recv() {
            match command {
                UiCommand::TerminalList { reply } => {
                    let _ = reply.send(Ok(json!({
                        "sessions": [{ "id": "term-1", "kind": "local", "title": "bash" }]
                    })));
                }
                UiCommand::TerminalWrite { id, bytes, reply } => {
                    let _ = reply.send(Ok(json!({ "id": id, "bytes": bytes.len() })));
                }
                other => {
                    let _ = other;
                }
            }
        }
    });

    let listed = services
        .terminal(
            &plugin(),
            &json!({ "method": "terminal/list", "params": {} }),
        )
        .expect("terminal list");
    assert_eq!(listed["sessions"][0]["id"], "term-1");

    let written = services
        .terminal(
            &plugin(),
            &json!({ "method": "terminal/write", "params": { "id": "term-1", "text": "ls\n" } }),
        )
        .expect("terminal write");
    assert_eq!(written["bytes"], 3);

    drop(services);
    let _ = window.join();
}

#[test]
fn an_unknown_terminal_method_is_not_found() {
    let (services, _commands) = services();
    let error = services
        .terminal(
            &plugin(),
            &json!({ "method": "terminal/unknown", "params": {} }),
        )
        .expect_err("unknown method");
    assert_eq!(error.code, -32601);
}

#[test]
fn a_terminal_write_needs_text_or_base64() {
    let (services, _commands) = services();
    let error = services
        .terminal(
            &plugin(),
            &json!({ "method": "terminal/write", "params": { "id": "term-1" } }),
        )
        .expect_err("missing payload");
    assert_eq!(error.code, -32602);
}

#[test]
fn the_window_answers_within_the_deadline() {
    let (services, commands) = services();
    // Nobody drains the commands: the call must time out instead of hanging.
    drop(commands);
    let started = std::time::Instant::now();
    let error = services
        .terminal(
            &plugin(),
            &json!({ "method": "terminal/list", "params": {} }),
        )
        .expect_err("no window");
    assert!(error.message.contains("busy") || error.message.contains("gone"));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn an_accepted_connection_attaches_through_the_bridge() {
    use std::{net::SocketAddr, net::TcpStream};

    let (bridge, commands) = PluginUiBridge::new(8);
    let (events, events_rx) = crossbeam_channel::unbounded();
    let runtime = Arc::new(RuntimeServices::new(
        None,
        events,
        std::env::temp_dir().join(format!("voidterm-attach-{}", std::process::id())),
        Arc::new(plugin_runtime::CurlFetcher),
    ));
    let variables = Arc::new(ui::variables::VariableStore::open(None));
    let services = Arc::new(AppServices::new(
        runtime,
        bridge,
        crossbeam_channel::unbounded().0,
        variables,
    ));
    let plugin = plugin();

    let started = services
        .listener(
            &plugin,
            &json!({ "method": "listener/start", "params": { "bind": "127.0.0.1:0" } }),
        )
        .expect("listener");
    let listener = started["id"].as_u64().expect("listener id");

    let bind: SocketAddr = services
        .listener(&plugin, &json!({ "method": "listener/list" }))
        .expect("list")["listeners"]
        .as_array()
        .expect("listeners")
        .iter()
        .find(|entry| entry["id"].as_u64() == Some(listener))
        .and_then(|entry| entry["bind"].as_str())
        .expect("bind")
        .parse()
        .expect("address");

    let stream = TcpStream::connect(bind).expect("connect");
    let peer = stream.local_addr().expect("peer");

    let (connection, accepted_peer) = loop {
        match events_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(net::NetEvent::Accepted {
                connection, peer, ..
            }) => break (connection, peer),
            Ok(_) => {}
            Err(error) => panic!("no accept event: {error}"),
        }
    };
    assert_eq!(accepted_peer, peer);

    let window = thread::spawn(move || {
        let command = commands
            .recv_timeout(Duration::from_secs(5))
            .expect("attach");
        match command {
            UiCommand::SessionAttach {
                connection: handle,
                title,
                reply,
            } => {
                assert_eq!(handle.id, connection);
                assert_eq!(handle.peer, peer);
                assert_eq!(title.as_deref(), Some("web-01"));
                let _ = reply.send(Ok(json!({ "id": "term-attached" })));
            }
            _ => panic!("expected SessionAttach"),
        }
    });

    let result = services
        .session_create(
            &plugin,
            &json!({
                "method": "session/create",
                "params": {
                    "kind": "connection",
                    "connection": connection,
                    "title": "web-01",
                }
            }),
        )
        .expect("attach");
    assert_eq!(result["id"], "term-attached");
    window.join().expect("window");

    let again = services
        .session_create(
            &plugin,
            &json!({
                "method": "session/create",
                "params": { "kind": "connection", "connection": connection }
            }),
        )
        .expect_err("a connection attaches once");
    assert!(
        again.message.contains("already attached"),
        "{}",
        again.message
    );

    let other = PluginId::new("dev.test.other").expect("plugin id");
    let denied = services
        .session_create(
            &other,
            &json!({
                "method": "session/create",
                "params": { "kind": "connection", "connection": connection }
            }),
        )
        .expect_err("only the listener owner attaches");
    assert!(
        denied.message.contains("another plugin"),
        "{}",
        denied.message
    );
}

#[test]
fn a_plugin_declares_a_variable_and_reads_it_back() {
    let (services, _commands) = services();
    let plugin = plugin();

    let declared = services
        .variables(
            &plugin,
            &json!({
                "method": "vars/define",
                "params": {
                    "name": "lhost",
                    "type": "string",
                    "label": "LHOST",
                    "description": "The address a payload calls back.",
                },
            }),
        )
        .expect("define");
    assert_eq!(declared["name"], "lhost");
    assert_eq!(declared["type"], "string");
    assert_eq!(declared["value"], "");
    assert_eq!(declared["owner"], "dev.test.services");

    let written = services
        .variables(
            &plugin,
            &json!({
                "method": "vars/set",
                "params": { "name": "lhost", "value": "10.0.0.1" },
            }),
        )
        .expect("set");
    assert_eq!(written["value"], "10.0.0.1");

    let read = services
        .variables(
            &plugin,
            &json!({ "method": "vars/get", "params": { "name": "lhost" } }),
        )
        .expect("get");
    assert_eq!(read["value"], "10.0.0.1");

    let listed = services
        .variables(&plugin, &json!({ "method": "vars/list", "params": {} }))
        .expect("list");
    let variables = listed["variables"].as_array().expect("variables");
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0]["name"], "lhost");
}

#[test]
fn a_variable_offers_the_list_it_was_declared_with() {
    let (services, _commands) = services();
    let plugin = plugin();

    let declared = services
        .variables(
            &plugin,
            &json!({
                "method": "vars/define",
                "params": {
                    "name": "wire",
                    "type": "string",
                    "options": ["cooked", "raw"],
                },
            }),
        )
        .expect("define");
    assert_eq!(declared["options"], json!(["cooked", "raw"]));

    let refused = services.variables(
        &plugin,
        &json!({
            "method": "vars/set",
            "params": { "name": "wire", "value": "other" },
        }),
    );
    assert!(refused.is_err(), "a value outside the list is refused");
}

#[test]
fn a_value_of_another_type_is_refused() {
    let (services, _commands) = services();
    let plugin = plugin();

    services
        .variables(
            &plugin,
            &json!({
                "method": "vars/define",
                "params": { "name": "rows", "type": "integer" },
            }),
        )
        .expect("define");

    let refused = services.variables(
        &plugin,
        &json!({
            "method": "vars/set",
            "params": { "name": "rows", "value": "forty" },
        }),
    );
    assert!(refused.is_err(), "text is not a whole number");
}

#[test]
fn a_plugin_cannot_delete_a_variable_it_does_not_own() {
    let (services, _commands) = services();
    let plugin = plugin();

    services
        .variables(
            &plugin,
            &json!({
                "method": "vars/set",
                "params": { "name": "lport", "value": 4444 },
            }),
        )
        .expect("set");

    let other = PluginId::new("dev.test.other").expect("plugin id");
    let refused = services.variables(
        &other,
        &json!({ "method": "vars/delete", "params": { "name": "lport" } }),
    );
    assert!(refused.is_err(), "another plugin may not delete it");

    let removed = services
        .variables(
            &plugin,
            &json!({ "method": "vars/delete", "params": { "name": "lport" } }),
        )
        .expect("delete");
    assert_eq!(removed["removed"], true);
}
