//! Workspace switcher panel and project list.

use super::*;

#[test]
fn the_workspace_switcher_keeps_the_branding_and_orders_projects_stably() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "switcher-open", PROJECT_FILES);
    let recent = temp_project("voidterm-window", "switcher-recent", PROJECT_FILES);
    let older = temp_project("voidterm-window", "switcher-older", PROJECT_FILES);
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_switcher(window, cx);
            workspace.settings.recent_projects = vec![recent.clone(), dir.clone()];
            workspace.switcher.projects = vec![older.clone(), dir.clone(), recent.clone()];
        });
    })
    .expect("reveal switcher");
    render_frames(&mut cx, handle, 20);
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        cx.capture_screenshot(handle)
            .expect("capture")
            .save(format!("{out}/switcher-pill.png"))
            .expect("save");
    }
    let found = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("switcher-terminal").is_some(),
                window.try_find("switcher-project-0").is_some(),
                window.try_find("switcher-project-1").is_some(),
                window.try_find("switcher-all-toggle").is_some(),
                window.try_find("switcher-all-project-0").is_some(),
                window.try_find("switcher-new-project").is_some(),
                window.try_find("sidebar-header-path").is_some(),
            )
        })
        .expect("window");
    assert_eq!(
        found,
        (true, true, true, true, false, true, true),
        "the switcher panel did not draw the expected rows, new-project button, or header path"
    );
    // Collapsing the sidebar while the pill is open keeps the expanded logo+title in the
    // rail header, where the extra width leaves room for it.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = false;
        cx.notify();
    });
    render_frames(&mut cx, handle, 20);
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        cx.capture_screenshot(handle)
            .expect("capture")
            .save(format!("{out}/switcher-rail.png"))
            .expect("save");
    }
    let collapsed = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("rail-header-expanded").is_some(),
                window.try_find("rail-open-project").is_some(),
                window.try_find("sidebar-header-path").is_some(),
            )
        })
        .expect("window");
    assert_eq!(
        collapsed,
        (true, true, false),
        "the collapsed sidebar with the pill open did not keep the expanded logo and title"
    );
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = true;
        cx.notify();
    });
    render_frames(&mut cx, handle, 20);
    let props = workspace.read_with(&cx, |workspace, _cx| workspace.switcher_props());
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "the switcher command did not open the panel"
    );
    assert!(
        !props.terminal_active,
        "project mode marked terminal mode active"
    );
    assert_eq!(
        props.active,
        Some(dir.canonicalize().expect("canonical project root"))
    );
    assert_eq!(props.projects.len(), 2);
    assert_eq!(
        props
            .projects
            .iter()
            .map(|project| project.path.clone())
            .collect::<Vec<_>>(),
        vec![
            dir.canonicalize().expect("canonical project root"),
            recent.canonicalize().expect("canonical recent project")
        ],
        "the project list is not in its stable alphabetical order"
    );
    assert!(!props.all_expanded, "All projects started unfolded");
    assert!(
        props.all.iter().any(|project| project.path == older),
        "the All projects group did not include the known project: {:?}",
        props
            .all
            .iter()
            .map(|project| &project.path)
            .collect::<Vec<_>>()
    );

    // Revealing the switcher focuses it and starts on the open project.
    let focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, _| workspace.focus.is_focused(window))
        })
        .expect("window");
    assert!(focused, "revealing the switcher did not focus it");
    let cursor = workspace.read_with(&cx, |workspace, _cx| workspace.switcher.cursor.clone());
    assert_eq!(
        cursor,
        Some(crate::workspace::switcher::SwitcherTarget::Project(
            dir.canonicalize().expect("canonical project root")
        ))
    );

    // Down moves the highlight to the other project without opening it; Enter then closes
    // the switcher, opens it, and keeps the rows in their stable order.
    type_keys(&mut cx, handle, &["down"]);
    let cursor = workspace.read_with(&cx, |workspace, _cx| workspace.switcher.cursor.clone());
    assert_eq!(
        cursor,
        Some(crate::workspace::switcher::SwitcherTarget::Project(
            recent.canonicalize().expect("canonical recent project")
        ))
    );
    let live = workspace.read_with(&cx, |workspace, _cx| workspace.switcher_props());
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "moving through projects closed the switcher"
    );
    assert_eq!(
        live.active,
        Some(dir.canonicalize().expect("current root")),
        "moving the highlight switched to the highlighted project before Enter"
    );
    let focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, _| workspace.focus.is_focused(window))
        })
        .expect("window");
    assert!(focused, "moving the highlight lost the switcher keyboard");
    type_keys(&mut cx, handle, &["enter"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let after = workspace.read_with(&cx, |workspace, _cx| workspace.switcher_props());
    assert_eq!(
        after.active,
        Some(recent.canonicalize().expect("recent root"))
    );
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "entering a project did not close the switcher"
    );
    assert_eq!(
        after
            .projects
            .iter()
            .map(|project| project.path.clone())
            .collect::<Vec<_>>(),
        props
            .projects
            .iter()
            .map(|project| project.path.clone())
            .collect::<Vec<_>>(),
        "switching projects reordered the switcher rows"
    );

    // Ctrl+Shift+Space opens the switcher directly.
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "the switcher chord did not open the panel"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "opening the switcher left the sidebar focused"
    );
    let focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, _| workspace.focus.is_focused(window))
        })
        .expect("window");
    assert!(focused, "opening the switcher did not give it the keyboard");
    type_keys(&mut cx, handle, &["up"]);
    let cursor = workspace.read_with(&cx, |workspace, _cx| workspace.switcher.cursor.clone());
    assert_eq!(
        cursor,
        Some(crate::workspace::switcher::SwitcherTarget::Project(
            dir.canonicalize().expect("canonical project root")
        )),
        "Up did not walk to the open project"
    );
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .project
            .as_ref()
            .map(|p| p.root.clone())),
        Some(recent.canonicalize().expect("canonical recent project")),
        "moving the highlight switched projects before Enter"
    );
    type_keys(&mut cx, handle, &["up"]);
    let cursor = workspace.read_with(&cx, |workspace, _cx| workspace.switcher.cursor.clone());
    assert_eq!(
        cursor,
        Some(crate::workspace::switcher::SwitcherTarget::AllToggle),
        "Up did not walk to All projects"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "moving the highlight closed the switcher"
    );
    type_keys(&mut cx, handle, &["up"]);
    let cursor = workspace.read_with(&cx, |workspace, _cx| workspace.switcher.cursor.clone());
    assert_eq!(
        cursor,
        Some(crate::workspace::switcher::SwitcherTarget::Terminal),
        "Up did not walk to Terminal mode"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.project.is_some()),
        "moving the highlight switched modes before Enter"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "moving the highlight to Terminal mode closed the switcher"
    );
    type_keys(&mut cx, handle, &["enter"]);
    let in_terminal = workspace.read_with(&cx, |workspace, _cx| workspace.project.is_none());
    assert!(in_terminal, "Enter on Terminal mode did not switch modes");
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "entering Terminal mode did not close the switcher"
    );

    // Right from the switcher returns to the project sidebar; Right again gives the
    // keyboard back to the terminal pane.
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "the switcher chord did not open the panel"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "opening the switcher left the sidebar focused"
    );
    type_keys(&mut cx, handle, &["right"]);
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Right in the switcher did not close it"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_some()),
        "Right in the switcher did not return focus to the space list"
    );
    type_keys(&mut cx, handle, &["right"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "Right from the space list did not leave it"
    );
    let pane_focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace.focused_pane(window, cx).is_some()
            })
        })
        .expect("window");
    assert!(
        pane_focused,
        "Right from the space list did not return the keyboard to the terminal pane"
    );

    // Interacting outside the pill closes it.
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "the switcher chord did not open the panel"
    );
    workspace.update(&mut cx, |workspace, cx| {
        workspace.switcher.all_expanded = true;
        cx.notify();
    });
    render_frames(&mut cx, handle, 20);
    click(&mut cx, handle, 900.0, 300.0);
    render_frames(&mut cx, handle, 20);
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "clicking outside the switcher did not close it"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "clicking outside the switcher left the space list focused"
    );
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "the switcher chord did not open the panel"
    );
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Ctrl+Shift+Space did not close the project list"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "a repeated Ctrl+Shift+Space left the space list focused"
    );
    render_frames(&mut cx, handle, 20);

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&recent);
    let _ = fs::remove_dir_all(&older);
}

#[test]
fn cycling_the_switcher_into_a_project_keeps_the_switcher_keyboard() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let first = temp_project("voidterm-window", "switcher-restore-first", PROJECT_FILES);
    let second = temp_project("voidterm-window", "switcher-restore-second", PROJECT_FILES);
    // The second project opens a note split with an editor in its saved session.
    write_session(&second, &foothold_session(&second));
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &first);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_switcher(window, cx);
            workspace.settings.recent_projects = vec![first.clone(), second.clone()];
            workspace.switcher.projects = vec![first.clone(), second.clone()];
        });
    })
    .expect("reveal switcher");
    render_frames(&mut cx, handle, 10);

    // Moving to the second project only moves the highlight.
    type_keys(&mut cx, handle, &["down"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| {
            workspace
                .project
                .as_ref()
                .is_some_and(|project| project.root == first)
        }),
        "moving the highlight switched to the second project before Enter"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "moving the highlight closed the switcher"
    );

    // Enter commits the highlighted project and starts its session restore off the UI
    // thread.
    type_keys(&mut cx, handle, &["enter"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| {
            workspace
                .project
                .as_ref()
                .is_some_and(|project| project.root == second)
        }),
        "Enter did not switch to the second project"
    );
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "entering the project did not close the switcher"
    );

    let _ = fs::remove_dir_all(&first);
    let _ = fs::remove_dir_all(&second);
}

#[test]
fn the_switcher_caps_the_projects_list_at_ten_rows_including_terminal_mode() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dirs: Vec<PathBuf> = (0..12)
        .map(|index| {
            temp_project(
                "voidterm-window",
                &format!("switcher-cap-{index:02}"),
                PROJECT_FILES,
            )
        })
        .collect();
    let open = dirs[11].clone();
    let mut cx = headless_context();
    let (_handle, workspace) = project_window(&mut cx, &open);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        workspace.settings.recent_projects = dirs.clone();
        workspace.switcher.projects = dirs.clone();
        cx.notify();
    });
    let props = workspace.read_with(&cx, |workspace, _cx| workspace.switcher_props());
    assert_eq!(
        props.projects.len(),
        9,
        "the Projects list did not keep nine projects plus Terminal mode"
    );
    assert!(
        props
            .projects
            .iter()
            .any(|project| crate::workspace::spaces::same_path(&project.path, &open)),
        "the open project fell out of the capped Projects list"
    );
    assert_eq!(
        props.all.len(),
        3,
        "the overflow projects did not move under All projects"
    );
    for dir in &dirs {
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn project_rows_offer_archive_unarchive_and_delete_in_the_switcher() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    // The open project keeps its data inside its working directory (`voidterm/`), so the
    // data moves with the working folder's own rule rather than the projects folder.
    let dir = temp_dir("voidterm-window", "project-menu-open");
    fs::create_dir_all(dir.join("voidterm")).expect("data folder");
    fs::write(dir.join("voidterm/voidterm.toml"), "[project]\n").expect("project config");
    fs::write(dir.join("voidterm/note.md"), "# Note\n\nText\n").expect("project note");
    crate::settings::Settings::load()
        .store()
        .opt_in_inside(&dir)
        .expect("opt in to in-tree data");
    let recent = temp_project("voidterm-window", "project-menu-recent", PROJECT_FILES);
    let store_root = temp_dir("voidterm-window", "project-menu-store");
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    workspace.update(&mut cx, |workspace, cx| {
        workspace.settings.projects_dir = store_root.clone();
        workspace
            .settings
            .store()
            .opt_in_inside(&dir)
            .expect("opt in under the store root");
        workspace.settings.recent_projects = vec![
            dir.canonicalize().expect("canonical open root"),
            recent.canonicalize().expect("canonical recent root"),
        ];
        workspace.refresh_switcher_projects();
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.toggle_switcher(window, cx);
        });
    })
    .expect("open the switcher");
    render_frames(&mut cx, handle, 20);

    // Right-clicking a project row offers Archive and Delete.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert_eq!(labels, vec!["Archive", "Delete"]);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(0, window, cx));
    })
    .expect("archive the project");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let archived = workspace.read_with(&cx, |workspace, _cx| {
        assert!(workspace.settings.store().is_archived(&recent));
        let props = workspace.switcher_props();
        assert!(
            !props
                .projects
                .iter()
                .any(|project| crate::workspace::spaces::same_path(&project.path, &recent)),
            "the archived project stayed in the active Projects list"
        );
        assert!(
            props
                .archived
                .iter()
                .any(|project| crate::workspace::spaces::same_path(&project.path, &recent)),
            "the archived project did not move to the Archived group"
        );
        assert!(
            props.archived_expanded,
            "archiving did not unfold the Archived group"
        );
        assert!(
            workspace
                .switcher_targets()
                .contains(&crate::workspace::switcher::SwitcherTarget::ArchivedToggle),
            "the Archived group is not reachable from the keyboard"
        );
        (props.archived.len(), workspace.switcher.archived_expanded)
    });
    assert_eq!((archived.0, archived.1), (1, true));
    let drawn = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("switcher-archived-toggle").is_some(),
                window.try_find("switcher-archived-project-0").is_some(),
                window.try_find("switcher-project-1").is_some(),
            )
        })
        .expect("window");
    assert_eq!(
        drawn,
        (true, true, false),
        "the Archived group or its row did not draw, or the archived row stayed active"
    );

    // The same menu now offers Unarchive.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert_eq!(labels, vec!["Unarchive", "Delete"]);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(0, window, cx));
    })
    .expect("unarchive the project");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(!workspace.settings.store().is_archived(&recent));
        let props = workspace.switcher_props();
        assert!(props.archived.is_empty());
        assert!(
            props
                .projects
                .iter()
                .any(|project| crate::workspace::spaces::same_path(&project.path, &recent)),
            "the unarchived project did not return to the active list"
        );
    });
    let toggle_gone = cx
        .update_window(handle, |_, window, _| {
            window.try_find("switcher-archived-toggle").is_none()
        })
        .expect("window");
    assert!(toggle_gone, "the empty Archived group stayed drawn");

    // Delete asks first; the working directory is untouched when confirmed.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(1, window, cx));
    })
    .expect("pick Delete");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert_eq!(
            workspace.overlays.confirm_project_delete.as_deref(),
            Some(std::slice::from_ref(&recent)),
            "Delete did not ask for confirmation"
        );
    });
    assert!(
        recent.is_dir(),
        "Delete removed the project before confirming"
    );
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_project(&recent, window, cx)
        });
    })
    .expect("confirm Delete");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(recent.is_dir(), "Delete removed the working directory");
        assert!(
            !workspace
                .settings
                .recent_projects
                .iter()
                .any(|path| crate::workspace::spaces::same_path(path, &recent)),
            "Delete kept the project in the recent list"
        );
        let props = workspace.switcher_props();
        assert!(
            !props
                .projects
                .iter()
                .chain(props.all.iter())
                .chain(props.archived.iter())
                .any(|project| crate::workspace::spaces::same_path(&project.path, &recent)),
            "the deleted project remained in the switcher"
        );
    });

    // Deleting the open project returns the window to terminal mode and moves its data
    // folder to the projects folder's trash.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_project_menu(dir.clone(), point(px(20.0), px(140.0)), cx);
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(1, window, cx));
    })
    .expect("pick Delete for the open project");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_project(&dir, window, cx)
        });
    })
    .expect("confirm Delete for the open project");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace.project.is_none(),
            "deleting the open project did not return the window to terminal mode"
        );
        let props = workspace.switcher_props();
        assert!(props.projects.is_empty());
        assert!(props.archived.is_empty());
        assert!(props.terminal_active);
    });
    assert!(
        dir.is_dir(),
        "deleting the open project removed its working folder"
    );
    assert!(
        !dir.join("voidterm").exists(),
        "the project's data folder was not moved to trash"
    );
    let trashed = fs::read_dir(store_root.join(".trash"))
        .expect("trash folder")
        .count();
    assert_eq!(
        trashed, 1,
        "expected the deleted project's data folder in trash"
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&recent);
    let _ = fs::remove_dir_all(&store_root);
}

#[test]
fn projects_can_be_multi_selected_and_acted_on_without_closing_the_switcher() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "switcher-multi-open", PROJECT_FILES);
    let recent = temp_project("voidterm-window", "switcher-multi-recent", PROJECT_FILES);
    let older = temp_project("voidterm-window", "switcher-multi-older", PROJECT_FILES);
    let store_root = temp_dir("voidterm-window", "switcher-multi-store");
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    let open_root = dir.canonicalize().expect("canonical open root");
    let recent = recent.canonicalize().expect("canonical recent root");
    let older = older.canonicalize().expect("canonical older root");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.settings.projects_dir = store_root.clone();
        workspace.settings.recent_projects = vec![dir.clone(), recent.clone(), older.clone()];
        workspace.switcher.projects = vec![dir.clone(), recent.clone(), older.clone()];
        workspace.refresh_switcher_projects();
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_switcher(window, cx));
    })
    .expect("open the switcher");
    render_frames(&mut cx, handle, 20);

    // Ctrl-click selects projects and keeps the switcher open without opening them.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.switcher_project_clicked(recent.clone(), false, true, window, cx);
            workspace.switcher_project_clicked(older.clone(), false, true, window, cx);
        });
    })
    .expect("select projects");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace.switcher.visible,
            "selecting a project closed the switcher"
        );
        assert_eq!(workspace.switcher.selected.len(), 2);
        assert!(workspace.switcher.selected.contains(&recent));
        assert!(workspace.switcher.selected.contains(&older));
        assert_eq!(
            workspace
                .project
                .as_ref()
                .map(|project| project.root.clone()),
            Some(open_root.clone()),
            "Ctrl-click opened a project instead of selecting it"
        );
        let props = workspace.switcher_props();
        assert!(
            props.selected.contains(&recent) && props.selected.contains(&older),
            "the selected projects were not drawn as selected"
        );
    });

    // Shift-click extends from the anchor across the visible rows.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.clear_switcher_selection();
            workspace.switcher_project_clicked(older.clone(), false, true, window, cx);
            workspace.switcher_project_clicked(recent.clone(), true, false, window, cx);
        });
    })
    .expect("range select projects");
    workspace.read_with(&cx, |workspace, _| {
        assert_eq!(
            workspace.switcher.selected.len(),
            3,
            "Shift-click did not select the visible range"
        );
        assert!(workspace.switcher.selected.contains(&dir));
        assert!(workspace.switcher.selected.contains(&recent));
        assert!(workspace.switcher.selected.contains(&older));
    });

    // Right-clicking inside the selection archives every selected project and keeps the
    // switcher open.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.clear_switcher_selection();
            workspace.switcher_project_clicked(recent.clone(), false, true, window, cx);
            workspace.switcher_project_clicked(older.clone(), false, true, window, cx);
            workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
            let menu = workspace.overlays.menu.as_ref().expect("the project menu");
            let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_ref()).collect();
            assert_eq!(labels, vec!["Archive", "Delete"]);
            let paths: Vec<PathBuf> = menu.items[0].args["paths"]
                .as_array()
                .expect("batch paths")
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(PathBuf::from)
                .collect();
            assert_eq!(
                paths.len(),
                2,
                "the menu did not carry the selection: {paths:?}"
            );
            assert!(paths.contains(&recent) && paths.contains(&older));
            workspace.run_menu(0, window, cx);
        });
    })
    .expect("archive the selection");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.switcher.visible,
            "archiving the selection closed the switcher"
        );
        assert!(workspace.settings.store().is_archived(&recent));
        assert!(workspace.settings.store().is_archived(&older));
        assert!(
            !workspace.settings.store().is_archived(&dir),
            "archiving the selection touched an unselected project"
        );
        assert!(
            workspace.switcher.archived_expanded,
            "archiving the selection collapsed the Archived group"
        );
    });

    // Delete on the multi-selection asks once for every selected project, and opening the
    // modal leaves the switcher open.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
            workspace.run_menu(1, window, cx);
        });
    })
    .expect("pick Delete for the selection");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.switcher.visible,
            "Delete closed the switcher when it opened the confirmation"
        );
        let opened = workspace
            .overlays
            .confirm_project_delete
            .as_ref()
            .expect("the delete confirmation");
        assert_eq!(opened.len(), 2, "Delete did not name the whole selection");
        assert!(opened.contains(&recent) && opened.contains(&older));
    });

    // Cancelling the modal leaves the switcher open.
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from("delete-project-cancel"), cx);
    })
    .expect("cancel Delete");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _| {
        assert!(workspace.overlays.confirm_project_delete.is_none());
        assert!(
            workspace.switcher.visible,
            "cancelling the confirmation closed the switcher"
        );
    });

    // Confirming deletes every selected project and keeps the switcher open.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project_menu(recent.clone(), point(px(20.0), px(140.0)), cx);
            workspace.run_menu(1, window, cx);
        });
    })
    .expect("pick Delete again");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from("delete-project-confirm"), cx);
    })
    .expect("confirm Delete");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.switcher.visible,
            "confirming Delete closed the switcher"
        );
        assert!(workspace.overlays.confirm_project_delete.is_none());
        assert!(!workspace.settings.store().is_archived(&recent));
        assert!(!workspace.settings.store().is_archived(&older));
        let props = workspace.switcher_props();
        assert!(
            !props
                .projects
                .iter()
                .chain(props.all.iter())
                .chain(props.archived.iter())
                .any(|project| {
                    crate::workspace::spaces::same_path(&project.path, &recent)
                        || crate::workspace::spaces::same_path(&project.path, &older)
                }),
            "the deleted projects stayed in the switcher"
        );
        assert!(
            workspace.switcher.selected.is_empty(),
            "the deleted projects stayed selected"
        );
    });
    assert!(dir.is_dir(), "deleting projects removed the open folder");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&recent);
    let _ = fs::remove_dir_all(&older);
    let _ = fs::remove_dir_all(&store_root);
}
