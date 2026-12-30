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

    use crate::ssh::RemoteHost;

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
            workspace.remotes = vec![RemoteHost::new("fake-host")];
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
        assert!(workspace.host_connected("fake-host", cx));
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

    // Disconnecting a path-only remote space removes it and returns the host to the
    // collapsed list.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.disconnect_remote(space, cx);
    });
    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(workspace.spaces.set.read(cx).len(), before);
        assert!(!workspace.host_connected("fake-host", cx));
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

    use crate::ssh::RemoteHost;

    let dir = temp_project("voidterm-window", "ssh-remotes-configure", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    workspace.update(&mut cx, |workspace, cx| {
        workspace.remotes = vec![RemoteHost::new("sec")];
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
        .update_window(handle, |_, window, _| window.try_find("Configure"))
        .expect("window");
    assert!(
        configure.is_some(),
        "the host dropdown has no Configure row"
    );

    // It opens the settings on the Remotes page, with the host in it.
    cx.update_window(handle, |_, window, cx| {
        window.click("Configure", cx);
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

    use crate::ssh::RemoteHost;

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
            workspace.remotes = vec![RemoteHost::new("fake-host")];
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
        assert!(!workspace.host_connected("fake-host", cx));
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

    let (server, client) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server_reader = server.try_clone().expect("server clone");
    let server_thread = std::thread::spawn(move || {
        let _ = term::agent::serve_io(server_reader, server);
    });
    let agent = crate::ssh_agent::test_client(client);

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
        workspace
            .ssh_agents
            .insert("fake-host".to_owned(), std::rc::Rc::new(agent));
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

    crate::code_view::write_atomic(&alpha_mirror, "changed-remote").expect("write mirror");
    assert_eq!(
        fs::read_to_string(dir.join("alpha.txt")).expect("remote file"),
        "changed-remote",
        "a write to the mirror did not upload to the remote file"
    );

    workspace.update(&mut cx, |workspace, _| {
        workspace.ssh_agents.clear();
    });
    drop(workspace);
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
    let (server, client) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server_reader = server.try_clone().expect("server clone");
    let server_thread = std::thread::spawn(move || {
        let _ = term::agent::serve_io(server_reader, server);
    });
    let agent = crate::ssh_agent::test_client(client);

    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        let index = workspace.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path(dir.clone(), "fake-host".to_owned()));
            spaces.len() - 1
        });
        workspace.spaces.active = Some(index);
        workspace
            .ssh_agents
            .insert("fake-host".to_owned(), std::rc::Rc::new(agent));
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
    let _ = server_thread.join();
    let _ = fs::remove_dir_all(&dir);
}
