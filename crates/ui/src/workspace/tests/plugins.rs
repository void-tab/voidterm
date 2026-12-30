//! Plugin panes and sidebar plugin controls.

use super::*;

#[test]
fn a_plugin_pane_opened_for_the_sidebar_is_drawn_in_the_sidebar() {
    let dir = temp_project("voidterm-window", "sidebar-pane", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    // The plugin opens a pane in the sidebar.
    let (reply, _answers) = std::sync::mpsc::channel();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_plugin_command(
                crate::plugin_ui::UiCommand::OpenPane {
                    plugin: PluginId::new("dev.test.sidebar").expect("plugin id"),
                    request: plugin_host::OpenPaneRequest {
                        pane_type: "listeners".to_owned(),
                        title: "Listeners".to_owned(),
                        location: plugin_host::SIDEBAR_PANE_LOCATION.to_owned(),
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
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The pane took no tab: the content panel keeps the terminal.
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tabs = &entry.tabs;
        assert!(
            tabs.iter()
                .all(|tab| !matches!(&tab.root, PaneNode::Leaf(Pane::Plugin { .. }))),
            "a sidebar pane must not open a tab"
        );
        let panes: Vec<String> = workspace
            .plugins
            .state
            .sidebar_panes()
            .into_iter()
            .map(|(_, pane)| format!("{} in {}", pane.id, pane.location))
            .collect();
        assert_eq!(panes.len(), 1, "{panes:?}");
    });

    // The sidebar draws the pane.
    cx.update_window(handle, |_, window, _| {
        window.try_find(SharedString::from(
            "plugin-pane-dev.test.sidebar.listeners.1",
        ))
    })
    .expect("window")
    .expect("the sidebar did not draw the plugin pane");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_pane_type_with_an_add_command_gets_a_plus_in_the_sidebar() {
    let dir = temp_project("voidterm-window", "sidebar-pane-add", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);
    let plugin = PluginId::new("dev.test.sidebar").expect("plugin id");

    // The plugin registers the pane type, with the command behind the `+`.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_plugin_command(
                crate::plugin_ui::UiCommand::RegisterContribution {
                    plugin: plugin.clone(),
                    contribution: plugin::Contribution::PaneType(plugin::contribution::PaneType {
                        id: "revshells".to_owned(),
                        title: "Revshells".to_owned(),
                        icon: None,
                        singleton: true,
                        add_command: Some(
                            plugin::contribution::CommandId::new("dev.test.sidebar.newlistener")
                                .expect("command id"),
                        ),
                    }),
                },
                _window,
                cx,
            );
        });
    })
    .expect("register the pane type");

    let (reply, _answers) = std::sync::mpsc::channel();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_plugin_command(
                crate::plugin_ui::UiCommand::OpenPane {
                    plugin: plugin.clone(),
                    request: plugin_host::OpenPaneRequest {
                        pane_type: "revshells".to_owned(),
                        title: "Revshells".to_owned(),
                        location: plugin_host::SIDEBAR_PANE_LOCATION.to_owned(),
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
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    cx.update_window(handle, |_, window, _| {
        window.try_find(SharedString::from(
            "plugin-pane-add-dev.test.sidebar.dev.test.sidebar.revshells.1",
        ))
    })
    .expect("window")
    .expect("the pane has no + in its title");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}
