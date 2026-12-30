//! Project mode: empty projects, the new-project modal, and the mode menu.

use super::*;

#[test]
fn a_project_with_no_notes_opens_on_a_terminal_path_space() {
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
        "empty-project",
        &[("voidterm.toml", "[project]\n")],
    );
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    workspace.update(&mut cx, |workspace, cx| {
        assert!(
            workspace.project.is_some(),
            "the directory opened as a workspace"
        );
        let spaces = workspace.spaces.set.read(cx);
        assert_eq!(spaces.len(), 1, "the empty project opened without a space");
        let entry = spaces.get(0).expect("a space");
        assert!(
            !entry.is_topical(),
            "the empty project opened on a note space"
        );
        assert_eq!(entry.root(), dir.as_path());
        assert_eq!(entry.tabs.len(), 1, "the path space has no tab");
        assert_eq!(
            entry.tabs[0].terminals().len(),
            1,
            "the path space's only tab is not a terminal"
        );
    });
    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.spaces.active),
        Some(0),
        "the window does not show the path space it opened"
    );

    render_frames(&mut cx, handle, 5);
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    assert!(
        texts
            .iter()
            .all(|text| !text.text().contains("No spaces yet")),
        "the window still offers the empty page: {:?}",
        texts.iter().map(|text| text.text()).collect::<Vec<_>>()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_fresh_project_window_opens_with_the_sidebar_showing() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "project-sidebar-open", PROJECT_FILES);
    let mut cx = headless_context();
    let (_handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // A project has its spaces and its file tree in the sidebar: it opens with it.
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.sidebar_visible),
        "project mode opened with the sidebar folded"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_new_project_modal_opens_a_project_and_project_mode_accepts_path_spaces() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "picker-open", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    let target = SharedString::from(dir.display().to_string());
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_new_project_dialog(window, cx);
            let input = workspace
                .overlays
                .new_project
                .as_ref()
                .expect("new-project modal")
                .input
                .clone();
            input.update(cx, |input, cx| input.set_value(target, window, cx));
            workspace.submit_new_project(window, cx);
        });
    })
    .expect("open the folder");

    workspace.update(&mut cx, |workspace, cx| {
        assert!(workspace.overlays.new_project.is_none());
        assert_eq!(workspace.spaces.set.read(cx).len(), 2);
        let project = workspace.project.as_ref().expect("a project");
        assert_eq!(
            project.root,
            dir.canonicalize().expect("canonical project root")
        );
    });

    // The plus defaults to a path space in project mode too.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_space(crate::sidebar::NewSpaceKind::Path, window, cx);
        });
    })
    .expect("create a path space");
    workspace.update(&mut cx, |workspace, cx| {
        assert_eq!(workspace.spaces.set.read(cx).len(), 3);
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .last()
            .expect("a path space");
        assert!(!entry.is_topical());
        assert!(!workspace.documents.editors.contains_key(&entry.id));
        assert_eq!(entry.tabs.len(), 1);
        let root = dir.canonicalize().expect("canonical path root");
        assert_eq!(entry.root(), root.as_path());
        let saved = Project::open(&dir, &dir).expect("reopen the project");
        assert_eq!(saved.path_spaces().len(), 1);
        assert_eq!(saved.path_spaces()[0].root, root);
    });

    // Adding a document upgrades it in place: same root, same terminal, a permanent doc tab.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.add_document(2, window, cx);
        });
    })
    .expect("add a document");
    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(2).expect("a space");
        assert!(entry.is_topical());
        assert!(entry.tabs[0].is_document());
        assert_eq!(entry.tabs.len(), 2);
        let root = dir.canonicalize().expect("canonical path root");
        assert_eq!(entry.root(), root.as_path());
        assert!(
            workspace
                .project
                .as_ref()
                .expect("a project")
                .spaces()
                .iter()
                .any(|space| space.name == entry.name())
        );
        let saved = Project::open(&dir, &dir).expect("reopen the project");
        assert!(saved.path_spaces().is_empty());
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_new_project_modal_rejects_nonfolders_and_creates_named_projects() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "plain");
    let target = dir.join("engagement");
    fs::create_dir_all(&target).expect("plain folder");

    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_new_project_dialog(window, cx)
        });
    })
    .expect("open new-project modal");
    render_frames(&mut cx, handle, 20);
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        cx.capture_screenshot(handle)
            .expect("capture")
            .save(format!("{out}/new-project-modal.png"))
            .expect("save");
    }

    let not_a_folder = dir.join("not-a-folder");
    fs::write(&not_a_folder, "plain").expect("write a file");
    let bad_value = SharedString::from(not_a_folder.display().to_string());
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_new_project_dialog(window, cx);
            let input = workspace
                .overlays
                .new_project
                .as_ref()
                .expect("new-project modal")
                .input
                .clone();
            input.update(cx, |input, cx| input.set_value(bad_value, window, cx));
            workspace.submit_new_project(window, cx);
        });
    })
    .expect("try a file");

    workspace.update(&mut cx, |workspace, _cx| {
        assert!(
            workspace.project.is_none(),
            "a file is not a project folder"
        );
        assert!(
            workspace
                .overlays
                .new_project
                .as_ref()
                .and_then(|dialog| dialog.error.clone())
                .is_some(),
            "the modal explains why the folder was rejected"
        );
    });

    let name = format!("engagement-{}", std::process::id());
    let name_value = SharedString::from(name.clone());
    let named_root = workspace.read_with(&cx, |workspace, _cx| {
        workspace.settings.projects_dir.join(&name)
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let input = workspace
                .overlays
                .new_project
                .as_ref()
                .expect("new-project modal")
                .input
                .clone();
            input.update(cx, |input, cx| input.set_value(name_value, window, cx));
            workspace.submit_new_project(window, cx);
        });
    })
    .expect("create the project");

    workspace.update(&mut cx, |workspace, _cx| {
        assert!(workspace.overlays.new_project.is_none());
        let project = workspace.project.as_ref().expect("a project");
        assert_eq!(
            project.root,
            named_root
                .canonicalize()
                .expect("canonical named project root")
        );
    });
    assert!(
        !dir.join("voidterm.toml").exists(),
        "the working directory keeps no marker"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&named_root);
}

#[test]
fn the_header_menu_swaps_modes() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "mode-swap", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    let menu_labels = |workspace: &Entity<Workspace>, cx: &mut HeadlessAppContext| {
        workspace.read_with(cx, |workspace, _cx| {
            workspace.overlays.menu.as_ref().map(|menu| {
                menu.items
                    .iter()
                    .map(|entry| entry.label.clone())
                    .collect::<Vec<_>>()
            })
        })
    };

    // Project mode offers a project swap and an exit to terminal mode, nothing else.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_mode_menu(point(px(20.0), px(20.0)), cx);
    });
    assert!(
        menu_labels(&workspace, &mut cx).is_some_and(|labels| {
            labels
                == [
                    "Open project…",
                    "New project…",
                    "Exit project",
                    "Toggle workspace switcher",
                ]
        }),
        "project mode menu is not Open project / New project / Exit project / Toggle workspace switcher"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.run_menu(2, window, cx);
        });
    })
    .expect("switch to terminal mode");
    workspace.update(&mut cx, |workspace, cx| {
        assert!(workspace.project.is_none());
        assert_eq!(workspace.spaces.set.read(cx).len(), 1);
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        assert!(!entry.is_topical());
        assert_eq!(entry.root(), dir.as_path());
        assert_eq!(entry.tabs.len(), 1);
        assert_eq!(entry.tabs[0].terminals().len(), 1);
    });

    // The folder still carries project metadata, so terminal mode offers re-entry.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_mode_menu(point(px(20.0), px(20.0)), cx);
    });
    assert!(
        menu_labels(&workspace, &mut cx).is_some_and(|labels| {
            labels
                == [
                    "Open project…",
                    "New project…",
                    "Enter project",
                    "Toggle workspace switcher",
                ]
        }),
        "terminal mode in a project folder is not Open project / New project / Enter project / Toggle workspace switcher"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.run_menu(2, window, cx);
        });
    })
    .expect("re-enter the project");
    workspace.update(&mut cx, |workspace, cx| {
        let project = workspace.project.as_ref().expect("a project");
        assert_eq!(
            project.root,
            dir.canonicalize().expect("canonical project root")
        );
        assert_eq!(workspace.spaces.set.read(cx).len(), 2);
    });
    assert!(dir.join("voidterm.toml").is_file());

    let _ = fs::remove_dir_all(&dir);
}
