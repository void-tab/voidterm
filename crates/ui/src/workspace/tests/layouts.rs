//! Layouts, startup profiles, output rules, and control requests.

use super::*;

#[test]
fn a_layout_applies_tabs_env_cwd_commands_and_shared_input_after_approval() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "layout-apply", PROJECT_FILES);
    let sub = dir.join("sub");
    fs::create_dir_all(&sub).expect("sub directory");
    fs::create_dir_all(dir.join(".voidterm/layouts")).expect("layouts dir");
    fs::write(
        dir.join(".voidterm/layouts/deploy.toml"),
        format!(
            "version = 1\nsidebar = true\nactive = {{ kind = \"note\", slug = \"foothold\" }}\n\n\
             [[spaces]]\nactive = 0\nkey = {{ kind = \"note\", slug = \"foothold\" }}\n\n\
             [[spaces.tabs]]\ncwd = {sub:?}\nenv = {{ LAYOUT_ENV = \"lay\" }}\nshared = true\n\
             startup = \"printf '%s' \\\"$LAYOUT_ENV\\\" > env.txt; pwd > cwd.txt\"\n\
             [spaces.tabs.root]\nkind = \"terminal\"\n\n\
             [[spaces.tabs]]\ncwd = {sub:?}\nshared = true\n\
             startup = \"printf two > two.txt\"\n\
             [spaces.tabs.root]\nkind = \"terminal\"\n",
            sub = sub.display().to_string(),
        ),
    )
    .expect("layout file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);

    // First use asks before running commands.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.apply_layout_named("deploy", window, cx);
        });
    })
    .expect("apply layout");
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .pending_layout
            .is_some()),
        "an unapproved layout with commands did not ask first"
    );
    assert!(
        !dir.join("env.txt").exists(),
        "a command ran before approval"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.confirm_pending_layout(window, cx)
        });
    })
    .expect("confirm layout");
    render_frames(&mut cx, handle, 10);

    let (sharing, selected, trusted) = workspace.read_with(&cx, |workspace, _cx| {
        let trusted = workspace
            .project
            .as_ref()
            .is_some_and(|project| project.is_layout_trusted("deploy"));
        (
            workspace.broadcast.is_sharing(),
            workspace.broadcast.len(),
            trusted,
        )
    });
    assert!(trusted, "approving a layout was not remembered");
    assert_eq!(
        selected, 2,
        "the layout's shared tabs were not all selected"
    );
    assert!(sharing, "the layout's shared tabs did not share input");

    let mut files = false;
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        if sub.join("env.txt").is_file() && sub.join("two.txt").is_file() {
            files = true;
            break;
        }
    }
    assert!(files, "the layout's startup commands did not run");
    assert_eq!(fs::read_to_string(sub.join("env.txt")).unwrap(), "lay");
    assert_eq!(
        fs::canonicalize(fs::read_to_string(sub.join("cwd.txt")).unwrap().trim()).unwrap(),
        fs::canonicalize(&sub).unwrap(),
        "the layout tab did not start in its cwd"
    );
    assert_eq!(fs::read_to_string(sub.join("two.txt")).unwrap(), "two");

    // Applying it again is already approved and does not ask.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.apply_layout_named("deploy", window, cx);
        });
    })
    .expect("apply approved layout");
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .pending_layout
            .is_none()),
        "an approved layout asked again"
    );

    // Save the current workspace from the palette command's prompt.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_save_layout_prompt(window, cx);
        });
    })
    .expect("open layout prompt");
    render_frames(&mut cx, handle, 5);
    type_keys(
        &mut cx,
        handle,
        &["s", "a", "v", "e", "d", "-", "1", "enter"],
    );
    render_frames(&mut cx, handle, 5);
    let saved = dir.join(".voidterm/layouts/saved-1.toml");
    assert!(saved.is_file(), "the layout prompt did not save the layout");
    assert!(fs::read_to_string(&saved).unwrap().contains("version"));

    // The palette lists the saved layout.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open palette");
    render_frames(&mut cx, handle, 5);
    let has_layout = workspace.read_with(&cx, |workspace, _| {
        workspace.overlays.palette.as_ref().is_some_and(|palette| {
            palette.sections.iter().any(|section| {
                section.heading == "Layouts"
                    && section.rows.iter().any(|row| row.title == "saved-1")
            })
        })
    });
    assert!(has_layout, "the palette does not list saved layouts");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_project_startup_layout_asks_before_running_its_commands() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project(
        "voidterm-window",
        "startup-layout",
        &[
            ("foothold.md", "# Foothold\n\nNo shells yet.\n"),
            (
                "voidterm.toml",
                "[project]\n\n[startup]\nlayout = \"boot\"\n",
            ),
        ],
    );
    fs::create_dir_all(dir.join(".voidterm/layouts")).expect("layouts dir");
    fs::write(
        dir.join(".voidterm/layouts/boot.toml"),
        format!(
            "version = 1\nsidebar = true\nactive = {{ kind = \"note\", slug = \"foothold\" }}\n\n\
             [[spaces]]\nactive = 0\nkey = {{ kind = \"note\", slug = \"foothold\" }}\n\n\
             [[spaces.tabs]]\nstartup = \"printf booted > boot.txt\"\n\
             [spaces.tabs.root]\nkind = \"terminal\"\ncwd = {dir:?}\n",
            dir = dir.display().to_string(),
        ),
    )
    .expect("layout file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .pending_layout
            .is_some()),
        "a startup layout with commands did not ask first"
    );
    assert!(
        !dir.join("boot.txt").exists(),
        "the startup layout ran before approval"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.confirm_pending_layout(window, cx)
        });
    })
    .expect("confirm startup layout");
    let mut ran = false;
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        if dir.join("boot.txt").is_file() {
            ran = true;
            break;
        }
    }
    assert!(ran, "the approved startup layout did not run its command");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_project_startup_profile_creates_the_startup_terminal_with_env_and_command() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project(
        "voidterm-window",
        "startup-profile",
        &[
            ("foothold.md", "# Foothold\n\nNo shells yet.\n"),
            (
                "voidterm.toml",
                "[project]\n\n[startup]\ncommand = \"printf '%s|%s' \\\"$START_ENV\\\" \\\"$PWD\\\" > startup.txt\"\nenv = { START_ENV = \"yes\" }\ncwd = \"sub\"\nshared = true\n",
            ),
        ],
    );
    let sub = dir.join("sub");
    fs::create_dir_all(&sub).expect("sub directory");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);

    let mut ran = false;
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        if sub.join("startup.txt").is_file() {
            ran = true;
            break;
        }
    }
    assert!(ran, "the startup command did not run");
    let text = fs::read_to_string(sub.join("startup.txt")).expect("startup output");
    let (env, cwd) = text.split_once('|').expect("env and cwd");
    assert_eq!(env, "yes", "the startup env was not applied");
    assert_eq!(
        fs::canonicalize(cwd.trim()).expect("cwd"),
        fs::canonicalize(&sub).expect("sub"),
        "the startup terminal did not start in startup.cwd"
    );
    let selected = workspace.read_with(&cx, |workspace, _| workspace.broadcast.len());
    assert_eq!(selected, 1, "startup.shared did not select the startup tab");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn output_rules_alert_and_append_matching_lines_to_a_note() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "rules", PROJECT_FILES);
    fs::write(
        dir.join(".voidterm/rules.toml"),
        "[[rules]]\nname = \"errors\"\npattern = \"(?i)error|failed\"\nalert = true\nnote = \"Foothold\"\n",
    )
    .expect("rules file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let block = crate::terminal_view::CommandBlock {
        command: "scan".to_owned(),
        exit_code: Some(0),
        output: Vec::new(),
        plain: "ok\nError: bad\nfailed hard\n".to_owned(),
        duration: None,
        truncated: false,
    };
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let space = workspace.spaces.active.expect("a space");
            let tab = workspace.active_tab_of(space, cx);
            workspace.apply_rules_to_block(space, tab, &block, window, cx);
        });
    })
    .expect("apply rules");
    render_frames(&mut cx, handle, 20);

    let (space_status, tab_status) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let tab = workspace.active_tab_of(space, cx);
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        (entry.status, entry.tabs[tab].status)
    });
    assert_eq!(space_status, Some(CommandStatus::Alert));
    assert_eq!(tab_status, Some(CommandStatus::Alert));

    let note = fs::read_to_string(dir.join("foothold.md")).expect("the note");
    assert!(
        note.contains("rule: errors")
            && note.contains("Error: bad")
            && note.contains("failed hard"),
        "the rule did not append its matching lines:\n{note}"
    );
    assert!(
        !note.contains("> ok"),
        "a non-matching line was copied:\n{note}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn control_requests_list_sessions_append_notes_and_run_commands() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "control", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
        });
    })
    .expect("terminal tab");
    render_frames(&mut cx, handle, 20);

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
    assert!(list.ok, "session.list failed: {:?}", list.error);
    let sessions = list
        .result
        .expect("result")
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(!sessions.is_empty(), "no sessions listed");
    let session = sessions[0]["session"]
        .as_str()
        .expect("a session id")
        .to_owned();

    let append = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_control(
                    crate::control::Request {
                        method: "note.append".to_owned(),
                        params: serde_json::json!({
                            "space": "Foothold",
                            "text": "control note",
                        }),
                    },
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    assert!(append.ok, "note.append failed: {:?}", append.error);
    render_frames(&mut cx, handle, 20);
    let note = fs::read_to_string(dir.join("foothold.md")).expect("the note");
    assert!(
        note.contains("control note"),
        "the note missed the append:\n{note}"
    );

    let run = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_control(
                    crate::control::Request {
                        method: "session.run".to_owned(),
                        params: serde_json::json!({
                            "session": session,
                            "command": "printf ctl-run",
                        }),
                    },
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    assert!(run.ok, "session.run failed: {:?}", run.error);
    let mut seen = false;
    for _ in 0..150 {
        render_frames(&mut cx, handle, 1);
        let text = workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .flat_map(|entry| entry.tabs.iter())
                .flat_map(|tab| tab.terminals())
                .find(|terminal| terminal.read(cx).session_id() == session)
                .and_then(|terminal| terminal.read(cx).plugin_snapshot(None).ok())
                .map(|snapshot| snapshot.text)
                .unwrap_or_default()
        });
        if text.contains("ctl-run") {
            seen = true;
            break;
        }
    }
    assert!(seen, "the control command did not run in the session");

    let unknown = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_control(
                    crate::control::Request {
                        method: "nope".to_owned(),
                        params: serde_json::Value::Null,
                    },
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    assert!(!unknown.ok);
    assert!(unknown.error.unwrap_or_default().contains("unknown"));

    let _ = fs::remove_dir_all(&dir);
}
