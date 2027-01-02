//! Remote spaces, SSH hosts, and remote file trees.

use super::*;

#[test]
fn connecting_a_host_creates_a_remote_space_and_reuses_the_master() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    use crate::ssh::Remote;

    let dir = temp_project("voidterm-window", "ssh-remote-tab", PROJECT_FILES);
    let log = dir.join("ssh.log");
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             case \"$*\" in *\"-O exit\"*) exit 0;; esac\n\
             args=\"$*\"\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -S) shift; if [ -n \"$1\" ]; then : > \"$1\"; fi ;;\n\
               esac\n\
               shift\n\
             done\n\
             printf '%s\\n' \"$args\" >> \"{}\"\n\
             exec /bin/sh\n",
            log.display()
        ),
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) = open_workspace_window_set_up(
        &mut cx,
        &dir,
        "/bin/sh",
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
        move |workspace| {
            workspace.ssh_program = script.display().to_string();
            workspace.remotes = vec![Remote::ssh_config("fake-host")];
        },
    );
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let before = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .remotes_menu
            .is_none()),
        "the host dropdown must start closed"
    );
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_remotes_menu(point(px(20.0), px(140.0)), cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .remotes_menu
            .is_some()),
        "the host dropdown overlay did not open"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.connect_host(0, window, cx);
        });
    })
    .expect("connect remote host");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .remotes_menu
            .is_none()),
        "connecting must close the overlay"
    );

    let (after, space, title) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.remote_host() == Some("fake-host"))
            .expect("a remote space");
        let title = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .last()
            .and_then(|tab| tab.terminals().first().cloned())
            .map(|terminal| terminal.read(cx).tab_title())
            .unwrap_or_default();
        (workspace.spaces.set.read(cx).len(), space, title)
    });
    assert_eq!(after, before + 1, "a remote space was not added");
    assert_eq!(title, "fake-host");
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert!(entry.is_remote());
        assert_eq!(entry.name(), "fake-host: ~");
        assert_eq!(entry.tabs.len(), 1);
        assert_eq!(workspace.spaces.active, Some(space));
        assert!(workspace.host_connected(&crate::ssh::RemoteId::ssh_config("fake-host"), cx));
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let first_args = loop {
        let args = fs::read_to_string(&log).unwrap_or_default();
        if !args.is_empty() {
            break args;
        }
        assert!(std::time::Instant::now() < deadline, "fake ssh never ran");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        first_args.contains("ControlMaster=auto"),
        "args: {first_args}"
    );
    assert!(
        first_args.contains("ControlPersist=600"),
        "args: {first_args}"
    );
    assert!(first_args.contains("-tt"), "args: {first_args}");
    assert!(first_args.contains("fake-host"), "args: {first_args}");

    // The fake client created the control socket, so a tab added to the remote space
    // must be a muxed client rather than another master.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    })
    .expect("open warm remote tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .len()
    });
    assert_eq!(tabs, 2, "the warm remote tab was not added");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let args = loop {
        let args = fs::read_to_string(&log).unwrap_or_default();
        if args.lines().count() >= 2 {
            break args;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the warm ssh client never ran; log: {args}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(
        args.lines().any(|line| line.contains("ControlMaster=no")),
        "args: {args}"
    );

    // A remote space can be deleted from its context menu; deleting it closes its
    // sessions and returns the host to the collapsed list.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_remote_space_menu(space, point(px(10.0), px(10.0)), cx);
    });
    workspace.read_with(&cx, |workspace, _| {
        let menu = workspace.overlays.menu.as_ref().expect("remote space menu");
        assert!(
            menu.items.iter().any(|item| item.label == "Delete space"),
            "the remote space menu must offer Delete space"
        );
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_space(space, window, cx);
        });
    })
    .expect("delete remote space");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(workspace.spaces.set.read(cx).len(), before);
        assert!(!workspace.host_connected(&crate::ssh::RemoteId::ssh_config("fake-host"), cx));
        assert_eq!(workspace.remotes.len(), 1);
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_remotes_section_opens_the_host_dropdown_from_its_own_button() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "ssh-remotes-add", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    // The Remotes section reads like Spaces: the header is a label, and the `+` in its
    // corner opens the host dropdown.
    let (add, header) = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("add-remote-button"),
                window.try_find("remotes-header"),
            )
        })
        .expect("window");
    assert!(add.is_some(), "the Remotes section has no `+`");
    assert!(header.is_none(), "the Remotes header is still a button");

    cx.update_window(handle, |_, window, cx| {
        window.click("add-remote-button", cx);
    })
    .expect("window");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .remotes_menu
            .is_some()),
        "the `+` did not open the host dropdown"
    );

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_host_dropdown_configures_the_remotes() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use crate::ssh::Remote;

    let dir = temp_project("voidterm-window", "ssh-remotes-configure", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    workspace.update(&mut cx, |workspace, cx| {
        workspace.remotes = vec![Remote::ssh_config("sec")];
        cx.notify();
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The dropdown ends with a Configure row.
    cx.update_window(handle, |_, window, cx| {
        window.click("add-remote-button", cx);
    })
    .expect("window");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let configure = cx
        .update_window(handle, |_, window, _| window.try_find("Manage remotes…"))
        .expect("window");
    assert!(
        configure.is_some(),
        "the host dropdown has no Manage remotes row"
    );

    // It opens the settings on the Remotes page, with the host in it.
    cx.update_window(handle, |_, window, cx| {
        window.click("Manage remotes…", cx);
    })
    .expect("window");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let section = workspace.read_with(&cx, |workspace, _cx| {
        workspace
            .overlays
            .settings_panel
            .as_ref()
            .map(|panel| panel.section)
    });
    assert_eq!(section, Some(SettingsSection::Remotes));
    let (host, reload) = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find(("settings-host", 0usize)),
                window.try_find("settings-reload"),
            )
        })
        .expect("window");
    host.expect("the Remotes page lists no host");
    reload.expect("the Remotes page has no reload button");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_note_connection_creates_a_path_remote_space_and_leaves_the_note_local() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    use crate::ssh::Remote;

    let dir = temp_project("voidterm-window", "ssh-remote-note", PROJECT_FILES);
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        "#!/bin/sh\ncase \"$*\" in *\"-O exit\"*) exit 0;; esac\nexec /bin/sh\n",
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) = open_workspace_window_set_up(
        &mut cx,
        &dir,
        "/bin/sh",
        WorkspaceKind::Project,
        TEST_WINDOW_SIZE,
        move |workspace| {
            workspace.ssh_program = script.display().to_string();
            workspace.remotes = vec![Remote::ssh_config("fake-host")];
        },
    );
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let (before, note_name) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("an active note space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert!(entry.is_topical());
        (workspace.spaces.set.read(cx).len(), entry.name().to_owned())
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.connect_host(0, window, cx);
        });
    })
    .expect("connect remote host");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);

    let remote_space = workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(
            workspace.spaces.set.read(cx).len(),
            before + 1,
            "a connection must create its own space"
        );
        let space = workspace.spaces.active.expect("the remote space is active");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert_eq!(entry.name(), "fake-host: ~");
        assert!(entry.is_remote());
        assert!(!entry.is_topical());
        assert_eq!(entry.tabs.len(), 1);
        assert!(
            workspace
                .spaces
                .set
                .read(cx)
                .get(space)
                .expect("a space")
                .tabs
                .iter()
                .flat_map(crate::workspace::Tab::terminals)
                .any(|terminal| terminal.read(cx).is_remote())
        );
        let local = (0..before)
            .find(|&index| {
                let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
                !entry.is_remote() && entry.is_topical()
            })
            .expect("the local note still has its space");
        assert_eq!(
            workspace
                .spaces
                .set
                .read(cx)
                .get(local)
                .expect("a space")
                .name(),
            note_name
        );
        assert!(
            workspace
                .space_rows(cx)
                .iter()
                .any(|row| row.index == local)
        );
        assert!(
            workspace
                .space_rows(cx)
                .iter()
                .all(|row| row.index != space)
        );
        let remote = workspace
            .remote_space_rows(cx)
            .into_iter()
            .find(|row| row.index == space)
            .expect("the remote space is a Remotes row");
        assert_eq!(remote.mark, SpaceMark::Remote);
        space
    });

    let tab = workspace.read_with(&cx, |workspace, cx| {
        workspace.active_tab_of(remote_space, cx)
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_tab(tab, window, cx));
    })
    .expect("close the remote tab");
    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(workspace.spaces.set.read(cx).len(), before);
        assert!(
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .all(|entry| !entry.is_remote())
        );
        assert!(
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .any(|entry| entry.is_topical() && entry.name() == note_name)
        );
        assert!(!workspace.host_connected(&crate::ssh::RemoteId::ssh_config("fake-host"), cx));
        assert!(workspace.remote_space_rows(cx).is_empty());
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_folded_sidebar_separates_the_remote_spaces_from_the_local_ones() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "rail-remote", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // A remote space joins the local ones, and the sidebar folds into the strip.
    let remote = workspace.update(&mut cx, |workspace, cx| {
        workspace.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path(dir.clone(), "fake-host".to_owned()));
        });
        workspace.sidebar_visible = false;
        cx.notify();
        workspace.spaces.set.read(cx).len() - 1
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let local = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .space_rows(cx)
            .first()
            .expect("a local space")
            .index
    });
    let (local_row, add_space, separator, remote_row, add_remote) = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find(("rail-space", local)),
                window.try_find("rail-add-space"),
                window.try_find("rail-separator"),
                window.try_find(("rail-remote-space", remote)),
                window.try_find("rail-add-remote-space"),
            )
        })
        .expect("window");
    let local_row = local_row.expect("the local space has a rail icon");
    let add_space = add_space.expect("the rail ends the local spaces with a button");
    let separator = separator.expect("the rail separates the local spaces from the remote ones");
    let remote_row = remote_row.expect("the remote space has a rail icon");
    let add_remote = add_remote.expect("the rail ends the remote spaces with a button");

    // The remote space sits below the separator, and both lists end with their own button.
    let top = |snapshot: &gpui_kit::base::test_support::ElementSnapshot| snapshot.bounds().origin.y;
    assert!(
        top(&local_row) < top(&add_space),
        "the local button follows the local spaces"
    );
    assert!(
        top(&add_space) < top(&separator),
        "the separator follows the local button"
    );
    assert!(
        top(&separator) < top(&remote_row),
        "the remote space follows the separator"
    );
    assert!(
        top(&remote_row) < top(&add_remote),
        "the remote button follows the remote spaces"
    );

    // The local button makes a space, the remote one opens the host dropdown.
    let before = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    cx.update_window(handle, |_, window, cx| {
        window.click("rail-add-space", cx);
    })
    .expect("window");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let after = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    assert_eq!(after, before + 1, "the rail button made no space");

    cx.update_window(handle, |_, window, cx| {
        window.click("rail-add-remote-space", cx);
    })
    .expect("window");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .remotes_menu
            .is_some()),
        "the rail button did not open the host dropdown"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_remote_space_lists_opens_and_writes_files_through_its_agent() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "remote-files");
    fs::create_dir_all(dir.join("sub")).expect("sub directory");
    fs::write(dir.join("alpha.txt"), "remote-data").expect("alpha");
    fs::write(dir.join("sub/nested.txt"), "nested").expect("nested");
    let _ = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&dir)
        .status();
    let _ = std::process::Command::new("git")
        .args(["-C"])
        .arg(&dir)
        .args(["symbolic-ref", "HEAD", "refs/heads/remote-test"])
        .status();

    let socket = dir.join("agent.sock");
    let daemon =
        ::remote::Daemon::bind(&socket, ::remote::DaemonConfig::default()).expect("daemon");
    let daemon_handle = daemon.handle();
    let server_thread = std::thread::spawn(move || {
        let _ = daemon.run();
    });
    let agent = ::remote::AgentClient::connect_socket(&socket).expect("agent client");

    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    workspace.update(&mut cx, |workspace, cx| {
        let index = workspace.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path(dir.clone(), "fake-host".to_owned()));
            spaces.len() - 1
        });
        workspace.spaces.active = Some(index);
        workspace.ssh_agents.insert(
            crate::ssh::RemoteId::ssh_config("fake-host"),
            std::rc::Rc::new(agent),
        );
        workspace.refresh_remote_tree("fake-host", &dir.to_string_lossy(), cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let props = workspace.read_with(&cx, |workspace, cx| workspace.file_tree_props(cx));
    assert!(
        props.root.starts_with("fake-host: "),
        "the remote tree header named {:?}",
        props.root
    );
    let names: Vec<&str> = props.rows.iter().map(|row| row.name.as_str()).collect();
    assert!(names.contains(&"alpha.txt"), "rows: {names:?}");
    assert!(names.contains(&"sub"), "rows: {names:?}");
    assert!(!names.contains(&".git"), "hidden entries leaked: {names:?}");

    let branch = workspace.read_with(&cx, |workspace, _| {
        workspace.remote_branch("fake-host", Some(&dir.to_string_lossy()))
    });
    assert_eq!(branch.as_deref(), Some("remote-test"));

    let sub_mirror = workspace
        .read_with(&cx, |workspace, _| {
            workspace
                .content
                .remote
                .files
                .iter()
                .find(|(_, entry)| entry.is_dir && entry.path.ends_with("/sub"))
                .map(|(path, _)| path.clone())
        })
        .expect("the sub directory row");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&sub_mirror, window, cx);
        });
    })
    .expect("expand remote directory");
    render_frames(&mut cx, handle, 5);
    let expanded = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .file_tree_props(cx)
            .rows
            .iter()
            .any(|row| row.name == "nested.txt")
    });
    assert!(
        expanded,
        "expanding a remote directory did not list its children"
    );

    let alpha_mirror = workspace
        .read_with(&cx, |workspace, _| {
            workspace.remote_mirror_path("fake-host", &dir.join("alpha.txt").to_string_lossy())
        })
        .expect("alpha mirror");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&alpha_mirror, window, cx);
        });
    })
    .expect("open remote file");
    let mut opened = false;
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        let text = workspace.read_with(&cx, |workspace, cx| {
            let active = workspace.active_tab(cx)?;
            active.panes().into_iter().find_map(|pane| match pane {
                Pane::Code(view) => Some(view.read(cx).text(cx)),
                _ => None,
            })
        });
        if text.as_deref() == Some("remote-data") {
            opened = true;
            break;
        }
    }
    assert!(
        opened,
        "the remote file did not open in the code editor with its content"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace
                .active_tab(cx)
                .and_then(|tab| {
                    tab.panes().into_iter().find_map(|pane| match pane {
                        Pane::Code(view) => Some(view),
                        _ => None,
                    })
                })
                .expect("the code pane");
            view.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    state.insert("changed-remote", window, cx);
                });
            });
        });
    })
    .expect("edit the remote file");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace
                .active_tab(cx)
                .and_then(|tab| {
                    tab.panes().into_iter().find_map(|pane| match pane {
                        Pane::Code(view) => Some(view),
                        _ => None,
                    })
                })
                .expect("the code pane");
            view.update(cx, |view, cx| view.save(cx));
        });
    })
    .expect("save the remote file");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut saved = false;
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        render_frames(&mut cx, handle, 1);
        if fs::read_to_string(dir.join("alpha.txt"))
            .is_ok_and(|text| text.contains("changed-remote"))
        {
            saved = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(saved, "an editor save did not reach the remote file");

    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    drop(workspace);
    daemon_handle.shutdown();
    let _ = server_thread.join();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_remote_tree_menu_creates_renames_and_deletes_entries() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "remote-menu");
    fs::write(dir.join("alpha.txt"), "alpha").expect("alpha");
    fs::create_dir_all(dir.join("target")).expect("target");
    fs::create_dir_all(dir.join("drop")).expect("drop");
    let socket = dir.join("agent.sock");
    let daemon =
        ::remote::Daemon::bind(&socket, ::remote::DaemonConfig::default()).expect("daemon");
    let daemon_handle = daemon.handle();
    let server_thread = std::thread::spawn(move || {
        let _ = daemon.run();
    });
    let agent = ::remote::AgentClient::connect_socket(&socket).expect("agent client");

    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        let index = workspace.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path(dir.clone(), "fake-host".to_owned()));
            spaces.len() - 1
        });
        workspace.spaces.active = Some(index);
        workspace.ssh_agents.insert(
            crate::ssh::RemoteId::ssh_config("fake-host"),
            std::rc::Rc::new(agent),
        );
        workspace.refresh_remote_tree("fake-host", &dir.to_string_lossy(), cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);

    let mirror = |cx: &HeadlessAppContext, path: &Path| -> PathBuf {
        workspace
            .read_with(cx, |workspace, _| {
                workspace.remote_mirror_path("fake-host", &path.to_string_lossy())
            })
            .expect("mirror path")
    };
    let alpha = mirror(&cx, &dir.join("alpha.txt"));
    let pick = |cx: &mut HeadlessAppContext, label: &str| {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let index = workspace
                    .overlays
                    .menu
                    .as_ref()
                    .expect("a menu")
                    .items
                    .iter()
                    .position(|item| item.label.as_ref() == label)
                    .unwrap_or_else(|| panic!("no {label:?} row"));
                workspace.run_menu(index, window, cx);
            });
        })
        .expect("pick a menu row");
    };

    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&alpha, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the remote row menu");
    workspace.read_with(&cx, |workspace, _cx| {
        let labels: Vec<&str> = workspace
            .overlays
            .menu
            .as_ref()
            .expect("the remote menu")
            .items
            .iter()
            .map(|item| item.label.as_ref())
            .collect();
        assert_eq!(
            labels,
            [
                "New file",
                "New folder",
                "Cut",
                "Copy",
                "Copy path",
                "Rename",
                "Delete"
            ]
        );
    });

    // New folder through the prompt.
    pick(&mut cx, "New folder");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let prompt = workspace
                .overlays
                .tree_prompt
                .as_ref()
                .expect("the remote prompt");
            let input = prompt.input.clone();
            input.update(cx, |input, cx| input.set_value("newdir", window, cx));
            workspace.submit_tree_prompt(window, cx);
        });
    })
    .expect("submit the folder name");
    cx.run_until_parked();
    assert!(
        dir.join("newdir").is_dir(),
        "the remote folder was not created"
    );

    // Rename alpha.txt to beta.txt.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&alpha, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the remote row menu");
    pick(&mut cx, "Rename");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let prompt = workspace
                .overlays
                .tree_prompt
                .as_ref()
                .expect("the remote rename prompt");
            let input = prompt.input.clone();
            input.update(cx, |input, cx| input.set_value("beta.txt", window, cx));
            workspace.submit_tree_prompt(window, cx);
        });
    })
    .expect("submit the new name");
    cx.run_until_parked();
    assert!(
        dir.join("beta.txt").is_file(),
        "the remote file was not renamed"
    );
    assert!(
        !dir.join("alpha.txt").exists(),
        "the old remote name stayed"
    );

    let beta = mirror(&cx, &dir.join("beta.txt"));
    let target = mirror(&cx, &dir.join("target"));
    let drop_dir = mirror(&cx, &dir.join("drop"));
    let open_row_menu = |cx: &mut HeadlessAppContext, path: &Path| {
        cx.update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_tree_row_menu(path, point(px(20.0), px(200.0)), cx);
            });
        })
        .expect("open the remote row menu");
    };

    // Copy beta.txt and paste it into target twice: the second copy gets a unique name.
    open_row_menu(&mut cx, &beta);
    pick(&mut cx, "Copy");
    workspace.read_with(&cx, |workspace, _| {
        let clipboard = workspace
            .content
            .remote
            .clipboard
            .as_ref()
            .expect("the remote clipboard");
        assert_eq!(clipboard.host, "fake-host");
        assert!(!clipboard.cut);
        assert_eq!(clipboard.entries.len(), 1);
        assert!(clipboard.entries[0].path.ends_with("/beta.txt"));
    });
    open_row_menu(&mut cx, &target);
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(
        dir.join("target/beta.txt").is_file(),
        "remote paste did not copy the file"
    );
    open_row_menu(&mut cx, &beta);
    pick(&mut cx, "Copy");
    open_row_menu(&mut cx, &target);
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(
        dir.join("target/beta copy.txt").is_file(),
        "the second remote copy reused the destination name"
    );

    // Cut beta.txt and paste it into drop: the file moves and the clipboard clears.
    open_row_menu(&mut cx, &beta);
    pick(&mut cx, "Cut");
    open_row_menu(&mut cx, &drop_dir);
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(!dir.join("beta.txt").exists(), "remote cut left the source");
    assert!(
        dir.join("drop/beta.txt").is_file(),
        "remote cut and paste did not move the file"
    );
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.content.remote.clipboard.is_none(),
            "the remote cut clipboard stayed after the move"
        );
    });

    // Drag the extra copy from target into drop: a move follows the dragged row.
    let extra = mirror(&cx, &dir.join("target/beta copy.txt"));
    workspace.update(&mut cx, |workspace, cx| {
        workspace.drop_tree_paths(&drop_dir, std::slice::from_ref(&extra), false, cx);
    });
    cx.run_until_parked();
    assert!(
        !dir.join("target/beta copy.txt").exists(),
        "the dragged remote file stayed behind"
    );
    assert!(
        dir.join("drop/beta copy.txt").is_file(),
        "the dragged remote file did not land in drop"
    );

    // Ctrl-drag (copy) the same file back into target under a unique name.
    let dragged_copy = mirror(&cx, &dir.join("drop/beta copy.txt"));
    workspace.update(&mut cx, |workspace, cx| {
        workspace.drop_tree_paths(&target, std::slice::from_ref(&dragged_copy), true, cx);
    });
    cx.run_until_parked();
    assert!(
        dir.join("drop/beta copy.txt").is_file(),
        "the drag copy removed its source"
    );
    assert!(
        dir.join("target/beta copy.txt").is_file(),
        "the drag copy did not land in target"
    );

    // Delete the moved file through the confirmation.
    let moved = mirror(&cx, &dir.join("drop/beta.txt"));
    open_row_menu(&mut cx, &moved);
    pick(&mut cx, "Delete");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.confirm_tree_deletion(cx));
    })
    .expect("confirm the remote delete");
    cx.run_until_parked();
    assert!(
        !dir.join("drop/beta.txt").exists(),
        "the remote file was not deleted"
    );

    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    drop(workspace);
    daemon_handle.shutdown();
    let _ = server_thread.join();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_remote_project_syncs_notes_opens_files_and_propagates_note_mutations() {
    use crate::ssh::Remote;

    let root = temp_dir("voidterm-window", "remote-project");
    fs::write(root.join("alpha.md"), "# Alpha\n\nbody\n").expect("alpha");
    fs::create_dir_all(root.join("src")).expect("src");
    fs::write(root.join("src").join("beta.txt"), "beta-data").expect("beta");
    let canonical_root = fs::canonicalize(&root).expect("canonical root");
    let socket = temp_dir("voidterm-window", "remote-project-agent").join("agent.sock");
    let daemon =
        ::remote::Daemon::bind(&socket, ::remote::DaemonConfig::default()).expect("daemon");
    let daemon_handle = daemon.handle();
    let server_thread = std::thread::spawn(move || {
        let _ = daemon.run();
    });
    let agent = ::remote::AgentClient::connect_socket(&socket).expect("agent client");
    let rpc = agent.rpc();
    let remote_id = crate::ssh::RemoteId::ssh_config("fake-host");

    let work = temp_dir("voidterm-window", "remote-project-work");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &work);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, _cx| {
        workspace.remotes = vec![Remote::ssh_config("fake-host")];
        workspace.remote_projects_path = work.join("remote-projects.toml");
        workspace
            .ssh_agents
            .insert(remote_id.clone(), std::rc::Rc::new(agent));
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_remote_project(
                &remote_id,
                &canonical_root.to_string_lossy(),
                window,
                cx,
            );
        });
    })
    .expect("open remote project");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let opened = workspace.read_with(&cx, |workspace, _| {
            workspace
                .project
                .as_ref()
                .and_then(|project| project.remote_origin().map(|_| true))
                .unwrap_or(false)
        });
        if opened {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the remote project did not open"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let mirror_root = workspace.read_with(&cx, |workspace, _| {
        let project = workspace.project.as_ref().expect("project");
        let (id, remote_root, mirror) = project.remote_origin().expect("remote origin");
        assert_eq!(id, &remote_id);
        assert_eq!(remote_root, canonical_root.to_string_lossy());
        assert_eq!(mirror, &project.root);
        assert_eq!(project.notes_root(), &project.root);
        project.root.clone()
    });
    assert!(mirror_root.join("alpha.md").is_file());
    assert!(!canonical_root.join(".voidterm").exists());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let tree_ready = workspace.read_with(&cx, |workspace, cx| {
            let props = workspace.file_tree_props(cx);
            !props.collapsed && props.rows.iter().any(|row| row.name == "alpha.md")
        });
        if tree_ready {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the remote project explorer did not list its files unfolded"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let note_mirror = mirror_root.join("alpha.md");
    workspace.read_with(&cx, |workspace, _| {
        assert_eq!(
            workspace.file_service.remote_of(&note_mirror),
            Some((
                remote_id.clone(),
                canonical_root
                    .join("alpha.md")
                    .to_string_lossy()
                    .into_owned()
            ))
        );
    });
    let space_names: Vec<String> = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .map(|entry| entry.name().to_owned())
            .collect()
    });
    assert!(
        space_names.iter().any(|name| name == "Alpha"),
        "remote note space missing: {space_names:?}"
    );

    // Open a remote file through the tree helper and wait for it to load.
    let beta_mirror = workspace
        .read_with(&cx, |workspace, _| {
            workspace.remote_mirror_path(
                "fake-host",
                &canonical_root.join("src/beta.txt").to_string_lossy(),
            )
        })
        .expect("beta mirror");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&beta_mirror, window, cx);
        });
    })
    .expect("open beta");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        cx.run_until_parked();
        let loaded = workspace.read_with(&cx, |workspace, cx| {
            workspace.active_tab(cx).is_some_and(|tab| {
                tab.panes().into_iter().any(|pane| match pane {
                    Pane::Code(view) => view.read(cx).text(cx) == "beta-data",
                    _ => false,
                })
            })
        });
        if loaded {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "remote file did not open"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // A remote-side change makes the next editor save conflict instead of overwriting.
    let beta_remote = canonical_root.join("src/beta.txt");
    let beta_remote_text = beta_remote.to_string_lossy().into_owned();
    let (_, etag) = rpc.read_file_info(&beta_remote_text).expect("stat beta");
    rpc.write_file_conditional(&beta_remote_text, b"remote-side", Some(etag), false, true)
        .expect("remote external write");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.active_tab(cx).and_then(|tab| {
                tab.panes().into_iter().find_map(|pane| match pane {
                    Pane::Code(view) => Some(view),
                    _ => None,
                })
            });
            if let Some(view) = view {
                view.update(cx, |view, cx| {
                    view.state.update(cx, |state, cx| {
                        state.insert("local-edit", window, cx);
                    });
                });
            }
        });
    })
    .expect("edit beta");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = workspace.active_tab(cx).and_then(|tab| {
                tab.panes().into_iter().find_map(|pane| match pane {
                    Pane::Code(view) => Some(view),
                    _ => None,
                })
            });
            if let Some(view) = view {
                view.update(cx, |view, cx| view.save(cx));
            }
        });
    })
    .expect("save beta");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        cx.run_until_parked();
        let conflict = workspace.read_with(&cx, |workspace, _| {
            workspace.overlays.code_conflict.is_some()
        });
        if conflict {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the remote conflict was not reported"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&beta_remote).expect("beta remote"),
        "remote-side",
        "the conflicting save overwrote the remote file"
    );

    // Creating, renaming and deleting a note syncs all three mutations to the host.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.create_space(window, cx));
    })
    .expect("create space");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let created_remote = loop {
        let candidates: Vec<PathBuf> = fs::read_dir(&canonical_root)
            .expect("read root")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.extension().and_then(|extension| extension.to_str()) == Some("md")
                    && path.file_stem().and_then(|stem| stem.to_str()) != Some("alpha")
            })
            .collect();
        if let Some(path) = candidates.first() {
            break path.clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "created note did not reach the host"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let created_mirror = {
        let remote_path = created_remote.to_string_lossy().into_owned();
        crate::file_service::mirror_path(&remote_id, &remote_path).expect("created mirror")
    };
    let created_index = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| {
                entry
                    .topical()
                    .is_some_and(|space| space.path == created_mirror)
            })
            .expect("new note space")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_notes(created_index, window, cx)
        });
    })
    .expect("open created note");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.rename_space(created_index, window, cx);
        });
    })
    .expect("rename space");
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        workspace.commit_title(created_index, "Renamed remote note", cx);
    });
    let renamed_remote = canonical_root.join("renamed-remote-note.md");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        if renamed_remote.is_file() && !created_remote.exists() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "renamed note did not reach the host"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_space(created_index, window, cx);
        });
    })
    .expect("delete space");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while renamed_remote.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "deleted note did not leave the host"
        );
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    drop(workspace);
    daemon_handle.shutdown();
    let _ = server_thread.join();
}

#[test]
fn creating_a_remote_project_from_the_modal_makes_a_missing_remote_folder() {
    use crate::ssh::Remote;

    let host_root = temp_dir("voidterm-window", "remote-new-project-host");
    let socket = temp_dir("voidterm-window", "remote-new-project-agent").join("agent.sock");
    let daemon =
        ::remote::Daemon::bind(&socket, ::remote::DaemonConfig::default()).expect("daemon");
    let daemon_handle = daemon.handle();
    let server_thread = std::thread::spawn(move || {
        let _ = daemon.run();
    });
    let agent = ::remote::AgentClient::connect_socket(&socket).expect("agent client");
    let remote_id = crate::ssh::RemoteId::ssh_config("fake-host");

    let work = temp_dir("voidterm-window", "remote-new-project-work");
    let control = crate::ssh::control_socket(&remote_id);
    if let Some(parent) = control.parent() {
        fs::create_dir_all(parent).expect("control directory");
    }
    let _ = fs::write(&control, b"");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &work);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, _cx| {
        workspace.remotes = vec![Remote::ssh_config("fake-host")];
        workspace.remote_projects_path = work.join("remote-projects.toml");
        workspace
            .ssh_agents
            .insert(remote_id.clone(), std::rc::Rc::new(agent));
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_new_project_dialog(window, cx)
        });
    })
    .expect("open new-project modal");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);

    let created_remote = host_root.join("nested/new-remote");
    let value = SharedString::from(created_remote.display().to_string());
    cx.update_window(handle, |_, window, cx| {
        window.click(("new-project-remote", 0usize), cx);
    })
    .expect("select remote host");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let dialog = workspace
                .overlays
                .new_project
                .as_ref()
                .expect("new-project modal");
            assert_eq!(dialog.remote.as_ref(), Some(&remote_id));
            dialog
                .input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        });
    })
    .expect("set remote path");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.submit_new_project(window, cx));
    })
    .expect("submit remote project");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let opened = workspace.read_with(&cx, |workspace, _| {
            workspace
                .project
                .as_ref()
                .and_then(|project| project.remote_origin().map(|_| true))
                .unwrap_or(false)
        });
        if opened {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the remote project did not open after creation"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let canonical = fs::canonicalize(&created_remote).expect("created remote folder");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.refresh_switcher_projects();
        let space = workspace
            .spaces
            .active
            .expect("a path space for the new remote project");
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("active space");
        assert!(
            entry
                .tabs
                .iter()
                .flat_map(crate::workspace::Tab::terminals)
                .any(|terminal| terminal.read(cx).is_remote()),
            "the first terminal of a remote project must open on the remote host"
        );
    });
    workspace.read_with(&cx, |workspace, _| {
        assert!(workspace.overlays.new_project.is_none());
        let project = workspace.project.as_ref().expect("project");
        let (id, root, _) = project.remote_origin().expect("remote origin");
        assert_eq!(id, &remote_id);
        assert_eq!(root, canonical.to_string_lossy());
        let props = workspace.switcher_props();
        let row = props
            .projects
            .iter()
            .find(|project| project.remote)
            .expect("the remote project is listed in the switcher");
        assert_eq!(row.path, project.root);
    });
    assert!(
        created_remote.is_dir(),
        "creating the remote project did not create its missing folder"
    );

    let mirror_root = workspace.read_with(&cx, |workspace, _| {
        workspace
            .project
            .as_ref()
            .expect("remote project")
            .root
            .clone()
    });
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_project_menu(mirror_root.clone(), point(px(20.0), px(140.0)), cx);
    });
    workspace.read_with(&cx, |workspace, _| {
        let menu = workspace.overlays.menu.as_ref().expect("project menu");
        assert!(
            menu.items.iter().any(|item| item.label == "Delete"),
            "a remote project row must offer Delete on right click"
        );
    });
    workspace.update(&mut cx, |workspace, _| {
        workspace.overlays.confirm_project_delete = Some(vec![mirror_root.clone()]);
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_projects(&[mirror_root.clone()], window, cx);
        });
    })
    .expect("delete remote project");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.project.is_none(),
            "the remote project stayed open"
        );
        assert!(
            workspace.remote_projects_store.projects.is_empty(),
            "the remote project record was not removed"
        );
    });
    assert!(!mirror_root.exists(), "the local mirror was not removed");
    assert!(
        created_remote.is_dir(),
        "deleting a remote project must not touch the host folder"
    );

    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    drop(workspace);
    let _ = fs::remove_file(&control);
    daemon_handle.shutdown();
    let _ = server_thread.join();
}

#[test]
fn connecting_a_remote_opens_an_unfolded_explorer_without_a_header_button() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    use crate::ssh::Remote;

    let dir = temp_project("voidterm-window", "remote-space-connect", PROJECT_FILES);
    let log = dir.join("ssh.log");
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             case \"$*\" in *\"-O exit\"*) exit 0;; esac\n\
             args=\"$*\"\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -S) shift; if [ -n \"$1\" ]; then : > \"$1\"; fi ;;\n\
               esac\n\
               shift\n\
             done\n\
             printf '%s\\n' \"$args\" >> \"{}\"\n\
             exec /bin/sh\n",
            log.display()
        ),
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let remote_id = crate::ssh::RemoteId::ssh_config("fake-host-space");
    let mut cx = headless_context();
    let (handle, workspace) = open_workspace_window_set_up(
        &mut cx,
        &dir,
        "/bin/sh",
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
        move |workspace| {
            workspace.ssh_program = script.display().to_string();
            workspace.remotes = vec![Remote::ssh_config("fake-host-space")];
        },
    );
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let windows_before = cx.update(|app| app.windows().len());

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.connect_remote(&remote_id, window, cx);
        });
    })
    .expect("connect remote");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 8);

    assert_eq!(
        cx.update(|app| app.windows().len()),
        windows_before,
        "Connect must open the remote space in the existing window"
    );
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.remote_id() == Some(&remote_id))
            .expect("a remote space");
        let entry = workspace.spaces.set.read(cx).get(entry).expect("a space");
        assert_eq!(entry.name(), "fake-host-space: ~");
        let props = workspace.file_tree_props(cx);
        assert!(
            !props.collapsed,
            "connecting must unfold the file tree so its rows are visible"
        );
        assert!(props.loading, "the remote tree starts in its loading state");
        assert!(props.root.contains("fake-host-space"));
    });
    let folder_button = cx
        .update_window(handle, |_, window, _| {
            window.try_find("files-open-remote-folder")
        })
        .expect("window");
    assert!(
        folder_button.is_none(),
        "the Files header must not show an Open Folder button"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !log.exists() {
        assert!(std::time::Instant::now() < deadline, "fake ssh never ran");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    let _ = fs::remove_file(crate::ssh::control_socket(&remote_id));
    let _ = fs::remove_dir_all(&dir);
}
