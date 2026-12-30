//! Session save/restore and project switching.

use super::*;

#[test]
fn a_session_brings_the_tabs_and_the_active_space_back() {
    let dir = temp_project("voidterm-window", "session-restore", PROJECT_FILES);
    write_session(&dir, &foothold_session(&dir));

    let (cx, handle, workspace) = session_window(&dir);
    let foothold = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.name().eq_ignore_ascii_case("foothold"))
            .expect("the foothold space")
    });

    let (tabs, active, ratio, title) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(foothold)
            .expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(foothold, cx)];
        let ratio = match &tab.root {
            PaneNode::Split { ratio, .. } => *ratio,
            _ => f32::NAN,
        };
        let title = tab
            .panes()
            .into_iter()
            .find_map(|pane| match pane {
                Pane::Terminal(terminal) => terminal.read(cx).user_title().map(str::to_owned),
                _ => None,
            })
            .expect("the saved shell");
        let active = workspace.active_tab_of(foothold, cx);
        (entry.tabs.len(), active, ratio, title)
    });

    // The note space keeps its document tab, and the saved split comes back beside it.
    assert_eq!(tabs, 2, "the space came back with the wrong number of tabs");
    assert_eq!(active, 1, "the saved tab is not the active one");
    assert_eq!(ratio, 0.3, "the divider came back at another width");
    assert_eq!(title, "logs", "the title the user gave the shell was lost");

    // The space that was active is the one the window opens on.
    let active_space = workspace.read_with(&cx, |workspace, _cx| workspace.spaces.active);
    assert_eq!(active_space, Some(foothold), "the wrong space is active");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_malformed_session_file_is_ignored() {
    let dir = temp_project("voidterm-window", "session-broken", PROJECT_FILES);
    fs::create_dir_all(dir.join(".voidterm")).expect("metadata dir");
    fs::write(
        dir.join(".voidterm").join("session.toml"),
        "this is not toml {{{",
    )
    .expect("session file");

    let (cx, handle, workspace) = session_window(&dir);
    let spaces = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    assert_eq!(
        spaces, 2,
        "the project did not open as it would on a first run"
    );
    let splits = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .filter(|tab| matches!(tab.root, PaneNode::Split { .. }))
            .count()
    });
    assert_eq!(splits, 0, "the broken file changed the window");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_session_naming_a_space_that_is_gone_is_skipped() {
    let dir = temp_project("voidterm-window", "session-missing-space", PROJECT_FILES);
    let mut file = foothold_session(&dir);
    file.spaces[0].key = crate::workspace::SpaceId::Note {
        id: None,
        slug: "gone".into(),
    };
    write_session(&dir, &file);

    let (cx, handle, workspace) = session_window(&dir);
    let splits = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .filter(|tab| matches!(tab.root, PaneNode::Split { .. }))
            .count()
    });
    assert_eq!(splits, 0, "the session of another space changed this one");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_window_writes_the_session_it_saved() {
    let dir = temp_project("voidterm-window", "session-write", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    cx.update_window(handle, |_, _, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.session.path = workspace.session_path();
            workspace.flush_session(cx);
        });
    })
    .expect("save the session");
    cx.run_until_parked();

    let path = dir.join(".voidterm").join("session.toml");
    let text = fs::read_to_string(&path).expect("the session file");
    let file: crate::workspace::session::SessionFile =
        toml::from_str(&text).expect("the session parses");
    assert_eq!(file.version, crate::workspace::session::SESSION_VERSION);
    assert_eq!(file.spaces.len(), 2, "{text}");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn switching_projects_keeps_the_live_projects_note_editor() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let first = temp_project("voidterm-window", "switch-notes-first", PROJECT_FILES);
    let second = temp_project("voidterm-window", "switch-notes-second", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &first);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);
    let before = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .document(0, cx)
            .map(|document| document.state.entity_id())
    });
    assert!(before.is_some(), "the first project has no note editor");

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&second, window, cx)
        });
    })
    .expect("switch project");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&first, window, cx)
        });
    })
    .expect("switch back");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);
    let after = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .document(0, cx)
            .map(|document| document.state.entity_id())
    });
    assert_eq!(before, after, "returning recreated the note editor");

    let _ = handle;
    let _ = fs::remove_dir_all(&first);
    let _ = fs::remove_dir_all(&second);
}

#[test]
fn switching_projects_keeps_the_old_projects_shell_live_with_its_history() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let first = temp_project("voidterm-window", "switch-live-first", PROJECT_FILES);
    let second = temp_project("voidterm-window", "switch-live-second", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &first);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let terminal = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.terminals())
            .next()
            .expect("the first project's shell")
    });
    let terminal_id = terminal.entity_id();
    let session_id = terminal.read_with(&cx, |terminal, _| terminal.session_id().to_owned());
    terminal.update(&mut cx, |terminal, cx| {
        terminal.run_command("printf alpha-kept", cx);
    });
    wait_for_terminal_text(&mut cx, handle, &terminal, "alpha-kept");

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&second, window, cx);
        });
    })
    .expect("switch project");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    // The retained project's session is still listed by the control API.
    let list = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_control(
                    crate::control::Request {
                        method: "session.list".to_owned(),
                        params: serde_json::Value::Null,
                    },
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    let listed = list
        .result
        .expect("result")
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        listed
            .iter()
            .any(|row| row["session"].as_str() == Some(session_id.as_str())),
        "the retained project's session is missing from {listed:?}"
    );

    // A command sent to the hidden session still runs: its pump does not depend on the
    // window painting it.
    let run = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_control(
                    crate::control::Request {
                        method: "session.run".to_owned(),
                        params: serde_json::json!({
                            "session": session_id,
                            "command": "printf beta-hidden",
                        }),
                    },
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    assert!(run.ok, "session.run failed: {:?}", run.error);
    wait_for_terminal_text(&mut cx, handle, &terminal, "beta-hidden");

    // Returning to the project shows the same shell with both outputs still in its history.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&first, window, cx);
        });
    })
    .expect("switch back");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let (same, text) = workspace.read_with(&cx, |workspace, cx| {
        let terminal = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.terminals())
            .next()
            .expect("the first project's shell");
        let text = terminal
            .read(cx)
            .plugin_snapshot(None)
            .map(|snapshot| snapshot.text)
            .unwrap_or_default();
        (terminal.entity_id(), text)
    });
    assert_eq!(same, terminal_id, "switching back created a fresh shell");
    assert!(
        text.contains("alpha-kept"),
        "the first output was lost:\n{text}"
    );
    assert!(
        text.contains("beta-hidden"),
        "the hidden output was lost:\n{text}"
    );

    let _ = handle;
    let _ = fs::remove_dir_all(&first);
    let _ = fs::remove_dir_all(&second);
}

#[test]
fn opening_a_project_restores_its_saved_session() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let first = temp_project("voidterm-window", "switch-restore-first", PROJECT_FILES);
    let second = temp_project("voidterm-window", "switch-restore-second", PROJECT_FILES);
    write_session(&second, &foothold_session(&second));
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &first);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&second, window, cx);
        });
    })
    .expect("switch project");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let (active, tabs, active_tab, title, session_path) =
        workspace.read_with(&cx, |workspace, cx| {
            let active = workspace.spaces.active.expect("an active space");
            let entry = workspace.spaces.set.read(cx).get(active).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(active, cx)];
            let title = tab
                .panes()
                .into_iter()
                .find_map(|pane| match pane {
                    Pane::Terminal(terminal) => terminal.read(cx).user_title().map(str::to_owned),
                    _ => None,
                })
                .expect("the saved shell");
            (
                entry.name().to_owned(),
                entry.tabs.len(),
                workspace.active_tab_of(active, cx),
                title,
                workspace.session.path.clone(),
            )
        });
    assert_eq!(active, "Foothold", "the saved active space did not open");
    assert_eq!(tabs, 2, "the saved split and document did not come back");
    assert_eq!(active_tab, 1, "the saved tab was not selected");
    assert_eq!(title, "logs", "the saved shell title was lost");
    assert_eq!(
        session_path,
        Some(second.join(".voidterm").join("session.toml")),
        "the window's session is still bound to the first project"
    );

    let _ = handle;
    let _ = fs::remove_dir_all(&first);
    let _ = fs::remove_dir_all(&second);
}
