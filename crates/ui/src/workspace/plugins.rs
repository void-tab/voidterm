//! Plugin integration: tabs, commands, approval rows, host services, and their tests.

mod commands;
mod rows;
mod services;
mod tabs;

use super::*;

#[cfg(test)]
use commands::activating_plugins;

pub(super) use rows::build_plugin_rows;
pub(super) use tabs::PluginTab;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::activating_plugins;
    use plugin::install::InstalledPlugin;
    use plugin::{Activation, Capability, PluginId, PluginManifest};

    fn manifest(id: &str, activation: &[&str]) -> PluginManifest {
        let activation: Vec<String> = activation
            .iter()
            .map(|entry| format!("\"{entry}\""))
            .collect();
        let text = format!(
            "schema = 1\nid = \"{id}\"\nname = \"One\"\nversion = \"0.1.0\"\napi = 1\nentry = \"bin/one\"\nactivation = [{}]\n",
            activation.join(", ")
        );
        PluginManifest::parse(&text).expect("manifest")
    }

    fn installed(id: &str, manifest: PluginManifest) -> InstalledPlugin {
        InstalledPlugin {
            id: PluginId::new(id).expect("plugin id"),
            dir: std::path::PathBuf::from("/tmp").join(id),
            manifest,
            state: plugin::install::PluginState::default(),
            project_local: false,
            state_key: id.to_owned(),
            fingerprint: None,
        }
    }

    #[test]
    fn a_plugin_activates_on_what_its_manifest_names() {
        let plugins = vec![
            installed(
                "dev.test.one",
                manifest("dev.test.one", &["startup", "command:dev.test.one.run"]),
            ),
            installed(
                "dev.test.two",
                manifest("dev.test.two", &["command:dev.test.two.run"]),
            ),
            installed(
                "dev.test.three",
                manifest("dev.test.three", &["project-open"]),
            ),
        ];

        let on_command = activating_plugins(
            &plugins,
            |activation| matches!(activation, Activation::Command(id) if id == "dev.test.one.run"),
        );
        assert_eq!(on_command, vec![PluginId::new("dev.test.one").expect("id")]);

        let on_project = activating_plugins(&plugins, |activation| {
            matches!(activation, Activation::ProjectOpen)
        });
        assert_eq!(
            on_project,
            vec![PluginId::new("dev.test.three").expect("id")]
        );
    }

    #[test]
    fn a_plugin_command_contribution_reaches_the_command_registry() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-command", "registry");
        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        let plugin = PluginId::new("dev.test.command").expect("plugin id");
        let command =
            plugin::contribution::CommandId::new("dev.test.command.run").expect("command id");
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_plugin_command(
                    crate::plugin_ui::UiCommand::RegisterContribution {
                        plugin: plugin.clone(),
                        contribution: plugin::Contribution::Command(
                            plugin::contribution::CommandContribution {
                                id: command.clone(),
                                title: "Run".to_owned(),
                                description: None,
                                category: None,
                                icon: None,
                                default_keys: Vec::new(),
                            },
                        ),
                    },
                    window,
                    cx,
                );
            });
        })
        .expect("register the command");

        // The window runs the command, so it sits in the registry under the id the plugin
        // published.
        let registered = workspace.read_with(&cx, |workspace, _cx| {
            workspace.plugins.commands.get(&command).is_some()
        });
        assert!(registered, "the plugin command is not in the registry");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_settings_page_is_rendered_in_settings() {
        use gpui_kit::SharedString;
        use gpui_kit::test::TestWindowExt as _;

        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-settings", "page");
        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        let plugin = PluginId::new("dev.test.preferences").expect("plugin id");
        let page = plugin::Contribution::SettingsPage(plugin::contribution::SettingsPage {
            id: "prefs".to_owned(),
            title: "Test preferences".to_owned(),
            icon: None,
            view: plugin::view::Node::Button(plugin::view::ButtonNode {
                id: "save".to_owned(),
                label: "Save test preferences".to_owned(),
                variant: None,
                icon: None,
                disabled: false,
            }),
        });
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_plugin_command(
                    crate::plugin_ui::UiCommand::RegisterContribution {
                        plugin: plugin.clone(),
                        contribution: page,
                    },
                    window,
                    cx,
                );
                workspace.open_settings_at(crate::workspace::SettingsSection::Plugins, window, cx);
            });
        })
        .expect("register and open settings");
        cx.run_until_parked();
        crate::test_support::render_frames(&mut cx, handle, 5);

        let found = cx
            .update_window(handle, |_, window, _| {
                window.try_find(SharedString::from(format!(
                    "plugin-view/{plugin}.settings-prefs/root/button/save"
                )))
            })
            .expect("window")
            .is_some();
        assert!(found, "the contributed settings page was not drawn");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_view_embeds_the_terminal_it_names() {
        use gpui_kit::SharedString;
        use gpui_kit::test::TestWindowExt as _;

        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-terminal", "embed");
        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        // The terminal of the window, by the id a plugin names it with.
        let session = workspace
            .read_with(&cx, |workspace, cx| {
                workspace
                    .plugin_terminals(cx)
                    .first()
                    .map(|(id, _)| id.clone())
            })
            .expect("the window has a terminal");

        // The plugin opens a pane and publishes a view that embeds that terminal.
        let plugin = PluginId::new("dev.test.embed").expect("plugin id");
        let (reply, answers) = std::sync::mpsc::channel();
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_plugin_command(
                    crate::plugin_ui::UiCommand::OpenPane {
                        plugin: plugin.clone(),
                        request: plugin_host::OpenPaneRequest {
                            pane_type: "log".to_owned(),
                            title: "Log".to_owned(),
                            ..plugin_host::OpenPaneRequest::default()
                        },
                        reply,
                    },
                    window,
                    cx,
                );
            });
        })
        .expect("open the pane");
        let pane = answers
            .recv()
            .expect("the pane id")
            .expect("the pane did not open");

        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let view = workspace
                    .plugin_view(&plugin, &pane)
                    .expect("the plugin view");
                view.update(cx, |view, cx| {
                    view.set_node(
                        plugin::view::Node::Terminal(plugin::view::TerminalNode {
                            terminal: session.clone(),
                        }),
                        window,
                        cx,
                    );
                });
            });
        })
        .expect("publish the view");
        crate::test_support::render_frames(&mut cx, handle, 5);

        // The pane draws the terminal, not the panel that names a missing one.
        let prefix = format!("{plugin}.{pane}");
        let embedded = cx
            .update_window(handle, |_, window, _| {
                window.try_find(SharedString::from(format!(
                    "plugin-view/{prefix}/root/terminal/"
                )))
            })
            .expect("window")
            .is_some();
        assert!(embedded, "the pane did not draw the terminal it named");

        let missing = cx
            .update_window(handle, |_, window, _| {
                window.try_find(SharedString::from(format!(
                    "plugin-view/{prefix}/root/terminal-missing/"
                )))
            })
            .expect("window")
            .is_some();
        assert!(!missing, "the pane said the terminal it named was missing");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_view_names_a_terminal_that_is_not_open() {
        use gpui_kit::SharedString;
        use gpui_kit::test::TestWindowExt as _;

        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-terminal", "missing");
        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        // The plugin opens a pane and publishes a view that names a session the
        // window does not have.
        let plugin = PluginId::new("dev.test.missing").expect("plugin id");
        let (reply, answers) = std::sync::mpsc::channel();
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_plugin_command(
                    crate::plugin_ui::UiCommand::OpenPane {
                        plugin: plugin.clone(),
                        request: plugin_host::OpenPaneRequest {
                            pane_type: "log".to_owned(),
                            title: "Log".to_owned(),
                            ..plugin_host::OpenPaneRequest::default()
                        },
                        reply,
                    },
                    window,
                    cx,
                );
            });
        })
        .expect("open the pane");
        let pane = answers
            .recv()
            .expect("the pane id")
            .expect("the pane did not open");

        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let view = workspace
                    .plugin_view(&plugin, &pane)
                    .expect("the plugin view");
                view.update(cx, |view, cx| {
                    view.set_node(
                        plugin::view::Node::Terminal(plugin::view::TerminalNode {
                            terminal: "no-such-session".to_owned(),
                        }),
                        window,
                        cx,
                    );
                });
            });
        })
        .expect("publish the view");
        crate::test_support::render_frames(&mut cx, handle, 5);

        // The pane names the terminal it could not find instead of drawing one.
        let prefix = format!("{plugin}.{pane}");
        let missing = cx
            .update_window(handle, |_, window, _| {
                window.try_find(SharedString::from(format!(
                    "plugin-view/{prefix}/root/terminal-missing/"
                )))
            })
            .expect("window")
            .is_some();
        assert!(
            missing,
            "the pane did not name the terminal it could not find"
        );

        let drawn = cx
            .update_window(handle, |_, window, _| {
                window.try_find(SharedString::from(format!(
                    "plugin-view/{prefix}/root/terminal/"
                )))
            })
            .expect("window")
            .is_some();
        assert!(!drawn, "the pane drew a terminal it does not have");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A host UI that answers nothing: the test approves plugins, it never runs them.
    struct SilentUi;

    impl plugin_host::HostUi for SilentUi {
        fn register_contribution(&self, _plugin: &PluginId, _contribution: plugin::Contribution) {}
        fn remove_plugin(&self, _plugin: &PluginId) {}
        fn update_sidebar_item(
            &self,
            _plugin: &PluginId,
            _item: plugin::contribution::SidebarItem,
        ) {
        }
        fn open_pane(
            &self,
            _plugin: &PluginId,
            _request: plugin_host::OpenPaneRequest,
        ) -> Result<String, String> {
            Err("no panes in this test".to_owned())
        }
        fn close_pane(&self, _plugin: &PluginId, _pane: &str) {}
        fn focus_pane(&self, _plugin: &PluginId, _pane: &str) {}
        fn invalidate_pane(&self, _plugin: &PluginId, _pane: &str) {}
        fn notify(&self, _plugin: &PluginId, _notification: plugin_host::Notification) {}
        fn confirm(&self, _plugin: &PluginId, _confirm: plugin_host::Confirm) -> bool {
            false
        }
        fn prompt(
            &self,
            _plugin: &PluginId,
            _prompt: plugin_host::Prompt,
        ) -> Option<serde_json::Value> {
            None
        }
    }

    /// The services a plugin may call: the test never runs a plugin, so every family
    /// refuses.
    struct SilentServices;

    impl plugin_host::HostServices for SilentServices {
        fn plugin_started(&self, _plugin: &PluginId, _tools: &[plugin::ToolSpec]) {}
        fn plugin_stopped(&self, _plugin: &PluginId) {}
        fn terminal(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no terminals in this test"))
        }
        fn session_create(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no sessions in this test"))
        }
        fn listener(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no listeners in this test"))
        }
        fn connection(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no connections in this test"))
        }
        fn transfer(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no transfers in this test"))
        }
        fn tool(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no tools in this test"))
        }
        fn http(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no http in this test"))
        }
        fn process(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no processes in this test"))
        }
        fn notes(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no notes in this test"))
        }
        fn clipboard(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no clipboard in this test"))
        }
        fn storage(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no storage in this test"))
        }
        fn variables(
            &self,
            _plugin: &PluginId,
            _params: &serde_json::Value,
        ) -> Result<serde_json::Value, plugin::RpcError> {
            Err(plugin::RpcError::internal("no variables in this test"))
        }
    }

    /// A host over a package that declares two capabilities.
    ///
    /// The package is written to `dir`, and the host keeps its state beside it.
    fn grant_host(dir: &std::path::Path) -> Arc<plugin_host::Host> {
        let package = dir.join("plugins").join("dev.test.grant");
        std::fs::create_dir_all(package.join("bin")).expect("package");
        std::fs::write(
            package.join("plugin.toml"),
            "schema = 1\nid = \"dev.test.grant\"\nname = \"Grant\"\nversion = \"0.1.0\"\napi = 1\nentry = \"bin/grant\"\n\n[capabilities]\nnetwork = true\nnotes = true\n",
        )
        .expect("manifest");
        std::fs::write(package.join("bin/grant"), b"#!/bin/sh\n").expect("entry");

        let config = plugin_host::HostConfig {
            plugins_dir: dir.join("plugins"),
            project: None,
            project_name: None,
            state_path: dir.join("plugins.toml"),
            audit_path: dir.join("audit.jsonl"),
            log_dir: dir.join("logs"),
            host_version: "test".to_owned(),
            auto_restart: false,
            events: crossbeam_channel::bounded(1).0,
            event_source: None,
        };
        Arc::new(
            plugin_host::Host::new(config, Arc::new(SilentUi), Arc::new(SilentServices))
                .expect("host"),
        )
    }

    #[test]
    fn an_approval_with_a_subset_grants_only_that_subset() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-grant", "subset");
        let host = grant_host(&dir);

        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        let plugin = PluginId::new("dev.test.grant").expect("plugin id");
        cx.update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.plugins.host = Some(Arc::clone(&host));
                workspace.refresh_plugin_rows();
                // The user kept the notes capability and turned the network one off.
                workspace.approve_plugin_with_grants(plugin.clone(), vec![Capability::Notes], cx);
            });
        })
        .expect("approve");

        // The plugin may use what the user granted, not what it declared.
        let installed = host
            .discover()
            .plugins
            .into_iter()
            .find(|installed| installed.id == plugin)
            .expect("the installed plugin");
        let granted = installed.granted_capabilities();
        assert!(
            granted.allows(Capability::Notes),
            "the granted capability must be in the grant"
        );
        assert!(
            !granted.allows(Capability::Network),
            "a capability the user turned off must not be granted"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_with_no_capabilities_can_be_approved() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-grant", "none");
        let package = dir.join("plugins").join("dev.test.none");
        std::fs::create_dir_all(package.join("bin")).expect("package");
        std::fs::write(
            package.join("plugin.toml"),
            "schema = 1\nid = \"dev.test.none\"\nname = \"None\"\nversion = \"0.1.0\"\napi = 1\nentry = \"bin/none\"\n",
        )
        .expect("manifest");
        std::fs::write(package.join("bin/none"), b"#!/bin/sh\n").expect("entry");
        let config = plugin_host::HostConfig {
            plugins_dir: dir.join("plugins"),
            project: None,
            project_name: None,
            state_path: dir.join("plugins.toml"),
            audit_path: dir.join("audit.jsonl"),
            log_dir: dir.join("logs"),
            host_version: "test".to_owned(),
            auto_restart: false,
            events: crossbeam_channel::bounded(1).0,
            event_source: None,
        };
        let host = Arc::new(
            plugin_host::Host::new(config, Arc::new(SilentUi), Arc::new(SilentServices))
                .expect("host"),
        );

        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        let plugin = PluginId::new("dev.test.none").expect("plugin id");
        cx.update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.plugins.host = Some(Arc::clone(&host));
                workspace.refresh_plugin_rows();
                workspace.approve_plugin_with_grants(plugin.clone(), Vec::new(), cx);
            });
        })
        .expect("approve");

        let installed = host
            .discover()
            .plugins
            .into_iter()
            .find(|installed| installed.id == plugin)
            .expect("the installed plugin");
        assert!(
            installed.is_approved(),
            "a plugin that requests no capabilities was not approved"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_approval_with_no_capabilities_is_not_an_approval() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let dir = crate::test_support::temp_dir("plugin-grant", "empty");
        let host = grant_host(&dir);

        let mut cx = crate::test_support::headless_context();
        let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();

        let plugin = PluginId::new("dev.test.grant").expect("plugin id");
        cx.update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.plugins.host = Some(Arc::clone(&host));
                workspace.refresh_plugin_rows();
                // The user trusts the plugin for nothing.
                workspace.approve_plugin_with_grants(plugin.clone(), Vec::new(), cx);
            });
        })
        .expect("approve");

        // Nothing was granted, so nothing was approved.
        let installed = host
            .discover()
            .plugins
            .into_iter()
            .find(|installed| installed.id == plugin)
            .expect("the installed plugin");
        assert!(
            !installed.is_approved(),
            "a plugin the user granted nothing must not be approved"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
