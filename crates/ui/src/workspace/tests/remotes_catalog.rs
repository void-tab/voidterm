//! Remotes catalog, menu visibility, settings form, picker, and authentication overlay.

use super::*;

use crate::ssh::{self, Remote, RemoteId};

fn needs_renderer() -> bool {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return false;
    }
    true
}

#[test]
fn the_remotes_menu_hides_git_hosts_and_reveals_them_on_toggle() {
    if !needs_renderer() {
        return;
    }
    let dir = temp_project("voidterm-window", "remotes-menu-hidden", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);
    workspace.update(&mut cx, |workspace, cx| {
        workspace.remotes = ssh::build_catalog(
            &ssh::RemotesStore::default(),
            "Host box\n    HostName build.example.test\n    User deploy\n\
             Host github.com\n    User git\n",
        );
        cx.notify();
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);

    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_remotes_menu(point(px(20.0), px(140.0)), cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    let (box_row, hidden_row, toggle, add, manage) = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("box"),
                window.try_find("github.com"),
                window.try_find("Show hidden (1)"),
                window.try_find("Add remote…"),
                window.try_find("Manage remotes…"),
            )
        })
        .expect("window");
    assert!(box_row.is_some(), "visible host missing");
    assert!(hidden_row.is_none(), "git host was listed by default");
    assert!(toggle.is_some(), "Show hidden toggle missing");
    assert!(add.is_some(), "Add remote row missing");
    assert!(manage.is_some(), "Manage remotes row missing");

    cx.update_window(handle, |_, window, cx| {
        window.click("Show hidden (1)", cx);
    })
    .expect("toggle hidden");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    let (box_row, hidden_row) = cx
        .update_window(handle, |_, window, _| {
            (window.try_find("box"), window.try_find("github.com"))
        })
        .expect("window");
    assert!(box_row.is_some());
    assert!(
        hidden_row.is_some(),
        "hidden host stayed hidden after toggle"
    );

    // Add remote opens the Remotes settings page with the form focused.
    cx.update_window(handle, |_, window, cx| {
        window.click("Add remote…", cx);
    })
    .expect("add remote");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    let section = workspace.read_with(&cx, |workspace, _| {
        workspace
            .overlays
            .settings_panel
            .as_ref()
            .map(|panel| panel.section)
    });
    assert_eq!(section, Some(SettingsSection::Remotes));
    let form = cx
        .update_window(handle, |_, window, _| {
            window.try_find("settings-remote-save")
        })
        .expect("window");
    assert!(form.is_some(), "the add form is not drawn");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_remotes_settings_page_validates_adds_edits_deletes_and_toggles() {
    if !needs_renderer() {
        return;
    }
    let dir = temp_project("voidterm-window", "remotes-settings", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);
    let config_path = dir.join("ssh_config");
    let store_path = dir.join("remotes.toml");
    fs::write(
        &config_path,
        "Host box\n    HostName build.example.test\n    User deploy\n",
    )
    .expect("ssh config");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.load_remotes_from(store_path.clone(), config_path.clone());
            workspace.reload_remotes(cx);
            workspace.open_settings_at(SettingsSection::Remotes, window, cx);
        });
    })
    .expect("settings");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let host = cx
        .update_window(handle, |_, window, _| {
            window.try_find(("settings-host", 0usize))
        })
        .expect("window");
    assert!(host.is_some(), "discovered host is missing from settings");
    let connect = cx
        .update_window(handle, |_, window, _| {
            window.try_find(("settings-remote-connect", 0usize))
        })
        .expect("window");
    assert!(connect.is_some(), "discovered host has no Connect action");

    let fill =
        |cx: &mut App, window: &mut Window, name: &str, host: &str, port: &str, args: &str| {
            workspace.update(cx, |workspace, cx| {
                let form = &workspace
                    .overlays
                    .settings_panel
                    .as_ref()
                    .expect("panel")
                    .remote_form;
                let fields = [
                    (form.name.clone(), name),
                    (form.host.clone(), host),
                    (form.user.clone(), "deploy"),
                    (form.port.clone(), port),
                    (form.identity_file.clone(), "~/.ssh/build"),
                    (form.proxy_jump.clone(), "bastion"),
                    (form.ssh_args.clone(), args),
                ];
                for (input, value) in fields {
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
                workspace.submit_remote_form(window, cx);
            });
        };

    // Invalid host is refused and nothing is written.
    cx.update_window(handle, |_, window, cx| {
        fill(cx, window, "Build box", "-bad", "2222", "");
    })
    .expect("invalid add");
    workspace.read_with(&cx, |workspace, _| {
        let error = workspace
            .overlays
            .settings_panel
            .as_ref()
            .and_then(|panel| panel.remote_form.error.clone());
        assert!(error.is_some(), "invalid host showed no error");
    });
    assert!(!store_path.exists(), "invalid remote wrote the store");

    // Invalid port is refused too.
    cx.update_window(handle, |_, window, cx| {
        fill(
            cx,
            window,
            "Build box",
            "build.example.test",
            "not-a-port",
            "",
        );
    })
    .expect("invalid port");
    workspace.read_with(&cx, |workspace, _| {
        let error = workspace
            .overlays
            .settings_panel
            .as_ref()
            .and_then(|panel| panel.remote_form.error.clone())
            .expect("port error");
        assert!(error.contains("Port"), "{error}");
    });

    // A valid remote is stored and appears in the catalog.
    cx.update_window(handle, |_, window, cx| {
        fill(
            cx,
            window,
            "Build box",
            "build.example.test",
            "2222",
            "-o StrictHostKeyChecking=yes",
        );
    })
    .expect("valid add");
    cx.run_until_parked();
    assert!(
        store_path.exists(),
        "valid remote did not write remotes.toml"
    );
    let stored = ssh::RemotesStore::load_from(&store_path).expect("load store");
    assert_eq!(stored.remotes.len(), 1);
    let saved = &stored.remotes[0];
    assert_eq!(saved.name, "Build box");
    assert_eq!(saved.host, "build.example.test");
    assert_eq!(saved.user.as_deref(), Some("deploy"));
    assert_eq!(saved.port, Some(2222));
    assert_eq!(saved.identity_file.as_deref(), Some("~/.ssh/build"));
    assert_eq!(saved.proxy_jump.as_deref(), Some("bastion"));
    assert_eq!(saved.ssh_args, ["-o", "StrictHostKeyChecking=yes"]);
    let id = RemoteId::stored(saved.id.clone());
    workspace.read_with(&cx, |workspace, cx| {
        assert!(workspace.remotes.iter().any(|remote| remote.id == id));
        let form = &workspace
            .overlays
            .settings_panel
            .as_ref()
            .expect("panel")
            .remote_form;
        assert_eq!(form.name.read(cx).value(), "");
    });

    // Edit loads the stored fields and saves the changed name.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.edit_stored_remote(&id, window, cx);
            let form = &workspace
                .overlays
                .settings_panel
                .as_ref()
                .expect("panel")
                .remote_form;
            assert_eq!(form.name.read(cx).value(), "Build box");
            form.name
                .update(cx, |input, cx| input.set_value("Build box 2", window, cx));
            workspace.submit_remote_form(window, cx);
        });
    })
    .expect("edit");
    let stored = ssh::RemotesStore::load_from(&store_path).expect("load store");
    assert_eq!(stored.remotes[0].name, "Build box 2");
    assert_eq!(stored.remotes.len(), 1, "edit duplicated the remote");
    let stored_id = stored.remotes[0].id.clone();

    // Delete removes the stored entry.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_stored_remote(&RemoteId::stored(stored_id.clone()), cx);
        });
    })
    .expect("delete");
    assert!(
        ssh::RemotesStore::load_from(&store_path)
            .expect("load store")
            .remotes
            .is_empty(),
        "delete left the stored remote"
    );

    // Hide/show on a discovered host writes manual overrides.
    let box_id = RemoteId::ssh_config("box");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.toggle_remote_hidden(&box_id, cx);
    });
    let stored = ssh::RemotesStore::load_from(&store_path).expect("load store");
    assert_eq!(stored.ssh_config.hidden, ["box"]);
    let box_remote = workspace.read_with(&cx, |workspace, _| {
        workspace
            .remotes
            .iter()
            .find(|remote| remote.id == box_id)
            .cloned()
            .expect("box")
    });
    assert!(box_remote.is_hidden());
    workspace.update(&mut cx, |workspace, cx| {
        workspace.toggle_remote_hidden(&box_id, cx);
    });
    let stored = ssh::RemotesStore::load_from(&store_path).expect("load store");
    assert!(stored.ssh_config.hidden.is_empty());
    assert_eq!(stored.ssh_config.shown, ["box"]);

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn choosing_a_remote_connects_into_the_current_window_as_a_remote_space() {
    if !needs_renderer() {
        return;
    }
    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_project("voidterm-window", "remote-picker", PROJECT_FILES);
    let log = dir.join("ssh.log");
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             case \"$*\" in *\"-O exit\"*) exit 0;; esac\n\
             printf '%s\\n' \"$*\" >> \"{}\"\n\
             exec /bin/sh\n",
            log.display()
        ),
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let (mut cx, handle, workspace) = session_window(&dir);
    workspace.update(&mut cx, |workspace, cx| {
        workspace.ssh_program = script.display().to_string();
        workspace.remotes = vec![Remote::ssh_config("fake-host")];
        workspace.remote_projects_store.remember(
            &RemoteId::ssh_config("fake-host"),
            "/srv/app",
            "app",
        );
        cx.notify();
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);

    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_remotes_menu(point(px(20.0), px(140.0)), cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    let before_windows = cx.update(|app| app.windows().len());
    cx.update_window(handle, |_, window, cx| {
        window.click("fake-host", cx);
    })
    .expect("connect remote host");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        cx.update(|app| app.windows().len()),
        before_windows,
        "connecting a host opens a remote space in the existing window"
    );
    workspace.read_with(&cx, |workspace, cx| {
        assert!(
            workspace.overlays.remotes_menu.is_none(),
            "menu stayed open"
        );
        let active = workspace
            .active_space_entry(cx)
            .expect("the connected remote space is active");
        assert_eq!(active.remote_host(), Some("fake-host"));
        assert!(
            !workspace.file_tree_props(cx).collapsed,
            "the remote explorer must open unfolded"
        );
    });

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_remote_folder_without_a_master_runs_the_auth_overlay() {
    if !needs_renderer() {
        return;
    }
    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_project("voidterm-window", "remote-auth", PROJECT_FILES);
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        "#!/bin/sh\n\
         case \"$*\" in *\"-O exit\"*) exit 0;; esac\n\
         sock=\"\"\n\
         while [ $# -gt 0 ]; do\n\
           case \"$1\" in -S) shift; sock=\"$1\";; esac\n\
           shift\n\
         done\n\
         sleep 0.2\n\
         if [ -n \"$sock\" ]; then : > \"$sock\"; fi\n\
         exec /bin/sh\n",
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let (mut cx, handle, workspace) = session_window(&dir);
    let id = RemoteId::ssh_config("fake-host");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.ssh_program = script.display().to_string();
        workspace.remotes = vec![Remote::ssh_config("fake-host")];
        cx.notify();
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);

    let socket = workspace.read_with(&cx, |_, _| ssh::control_socket(&id));
    let _ = fs::remove_file(&socket);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.begin_remote_folder(&id, window, cx);
        });
    })
    .expect("begin remote folder");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.overlays.auth.is_some(),
            "missing control master did not open the auth overlay"
        );
    });
    let (cancel, retry) = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("auth-cancel"),
                window.try_find("auth-retry"),
            )
        })
        .expect("window");
    assert!(cancel.is_some(), "auth overlay has no Cancel");
    assert!(retry.is_some(), "auth overlay has no Retry");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        render_frames(&mut cx, handle, 1);
        if workspace.read_with(&cx, |workspace, _| workspace.overlays.auth.is_none()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the auth overlay never closed after the control socket appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.overlays.remote_folder.is_some(),
            "the folder browser did not open after authentication"
        );
    });
    workspace.update(&mut cx, |workspace, cx| {
        workspace.overlays.remote_folder = None;
        workspace.overlays.auth = None;
        cx.notify();
    });
    let _ = fs::remove_file(&socket);
    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}
