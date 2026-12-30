//! Command palette, context menus, and command visibility.

use super::*;

#[test]
fn terminal_mode_offers_no_note_command_and_project_mode_offers_them() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "quickshell-mode");

    let mut cx = headless_context();
    // The launch directory is a plain one: the window opens in terminal mode.
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    // The space's menu: a quickshell settles into a note, and terminal mode has
    // none, so the menu does not offer one.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_space_menu(0, point(px(20.0), px(20.0)), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert!(
        !labels.iter().any(|label| label.contains("quickshell")),
        "terminal mode offers a quickshell: {labels:?}"
    );

    // The palette: the commands that need a note have nothing to act on in
    // terminal mode, so they are not listed.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open the palette");
    cx.run_until_parked();
    let rows = workspace.read_with(&cx, |workspace, _cx| palette_rows(workspace));
    assert!(
        !rows.iter().any(|id| id.contains("quickshell")),
        "terminal mode lists a quickshell command: {rows:?}"
    );
    assert!(
        !rows.iter().any(|id| id.contains("insert-selection")),
        "terminal mode lists a command that inserts into a note: {rows:?}"
    );
    assert!(
        rows.iter().any(|id| id == "core.app.settings")
            && rows.iter().any(|id| id == "core.app.settings-look"),
        "the palette does not surface settings: {rows:?}"
    );
    assert!(
        rows.iter().any(|id| id == "core.space.new-path")
            && rows.iter().any(|id| id == "core.space.toggle-files"),
        "the palette does not surface space commands: {rows:?}"
    );
    assert!(
        !rows.iter().any(|id| id == "core.space.new-note")
            && !rows.iter().any(|id| id == "core.space.add-document")
            && !rows.iter().any(|id| id == "core.space.notes"),
        "terminal mode lists note-space commands: {rows:?}"
    );

    // Project mode: the note commands are back, in the palette and in the menu
    // of a path space.
    let project_dir = temp_project("voidterm-window", "quickshell-mode-project", PROJECT_FILES);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_project(&project_dir, window, cx);
            workspace.create_path_space(window, cx);
        });
    })
    .expect("open the project");
    cx.run_until_parked();

    let path_space = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| !entry.is_topical())
            .expect("a path space")
    });
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_space_menu(path_space, point(px(20.0), px(20.0)), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert!(
        labels.iter().any(|label| label == "New quickshell"),
        "project mode does not offer a quickshell: {labels:?}"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open the palette");
    cx.run_until_parked();
    let rows = workspace.read_with(&cx, |workspace, _cx| palette_rows(workspace));
    assert!(
        rows.iter().any(|id| id.contains("quickshell")),
        "project mode lists no quickshell command: {rows:?}"
    );
    assert!(
        rows.iter().any(|id| id.contains("insert-selection")),
        "project mode lists no command that inserts into a note: {rows:?}"
    );
    assert!(
        rows.iter().any(|id| id == "core.space.new-note")
            && rows.iter().any(|id| id == "core.space.add-document")
            && rows.iter().any(|id| id == "core.space.notes"),
        "project mode lists no note-space commands: {rows:?}"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&project_dir);
}

#[test]
fn terminal_mode_offers_no_insert_selection_into_note() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("voidterm-window", "insert-selection");
    // A shell that prints something: the terminal has a screen to select.
    let script = dir.join("fake-shell.sh");
    fs::write(
        &script,
        "#!/bin/sh\necho hello\nwhile IFS= read -r line; do :; done\n",
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    // The launch directory is a plain one: the window opens in terminal mode.
    let (handle, workspace) = open_workspace_window(
        &mut cx,
        &dir,
        &script.display().to_string(),
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
    );
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    // The user selects the terminal's text.
    let terminal = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0]
            .terminals()
            .first()
            .cloned()
            .expect("a terminal")
    });
    terminal.update(&mut cx, |terminal, cx| terminal.select_all(cx));
    assert!(
        terminal.read_with(&cx, |terminal, _| terminal.has_selection()),
        "the terminal has no selection to insert"
    );

    // Terminal mode: the selection has nowhere to go, so the menu does not offer
    // to insert it.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_menu(point(px(20.0), px(20.0)), terminal.clone(), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert!(
        !labels
            .iter()
            .any(|label| label.contains("Insert selection")),
        "terminal mode offers to insert the selection into a note: {labels:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_terminal_pane_menu_offers_selection_actions_only_with_a_selection() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_project("voidterm-window", "pane-menu", PROJECT_FILES);
    let shell_dir = temp_dir("voidterm-window", "pane-menu-shell");
    let script = shell_dir.join("fake-shell.sh");
    fs::write(
        &script,
        "#!/bin/sh\necho hello\nwhile IFS= read -r line; do :; done\n",
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) =
        project_window_with_shell(&mut cx, &dir, &script.display().to_string());
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    let terminal = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .terminal_tab(None)
            .and_then(|index| {
                workspace
                    .spaces
                    .set
                    .read(cx)
                    .get(space)
                    .expect("a space")
                    .tabs
                    .get(index)
                    .and_then(|tab| tab.terminals().into_iter().next())
            })
            .expect("a terminal")
    });
    assert!(
        !terminal.read_with(&cx, |terminal, _| terminal.has_selection()),
        "the terminal opened with a selection"
    );

    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_menu(point(px(20.0), px(20.0)), terminal.clone(), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert_eq!(
        labels,
        vec![
            "Paste".to_owned(),
            "Split right".to_owned(),
            "Split down".to_owned(),
            "Close pane".to_owned(),
            "Notify on command finish".to_owned(),
        ],
        "the pane menu offers selection actions without a selection or removed actions"
    );

    terminal.update(&mut cx, |terminal, cx| terminal.select_all(cx));
    assert!(
        terminal.read_with(&cx, |terminal, _| terminal.has_selection()),
        "the terminal has no selection"
    );
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_menu(point(px(20.0), px(20.0)), terminal.clone(), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert_eq!(
        labels,
        vec![
            "Insert selection into note".to_owned(),
            "Copy".to_owned(),
            "Paste".to_owned(),
            "Split right".to_owned(),
            "Split down".to_owned(),
            "Close pane".to_owned(),
            "Notify on command finish".to_owned(),
        ],
        "the pane menu does not offer selection insertion and copy for a selection"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&shell_dir);
}

#[test]
fn the_palette_chord_opens_the_palette_and_never_reaches_the_program() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("voidterm-window", "palette-chord");
    let log = dir.join("lines.log");
    let script = dir.join("fake-shell.sh");
    // The fake shell writes down every line it reads. A line that carries the chord
    // would show the chord in the log.
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nwhile IFS= read -r line; do printf '[%s]\\n' \"$line\" >> {}; done\n",
            log.display()
        ),
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = open_workspace_window(
        &mut cx,
        &dir,
        &script.display().to_string(),
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
    );
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    // The terminal has the focus, so the chord reaches it before the window does.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let terminal = workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0]
                .terminals()
                .first()
                .cloned()
                .expect("a terminal");
            terminal.read(cx).focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus");
    render_frames(&mut cx, handle, 5);

    // The chord is the window's: it opens the palette and never reaches the program.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-shift-p").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.overlays.palette.is_some()),
        "the chord did not open the palette"
    );

    // Close the palette, so the terminal has the focus again, and send a line.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_palette(window, cx));
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let seen = fs::read_to_string(&log).unwrap_or_default();
    assert!(seen.contains("[]"), "the program read no line: {seen:?}");
    assert!(
        !seen.contains('\u{10}'),
        "the chord reached the program: {seen:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_palette_lists_the_core_and_extension_commands_and_runs_the_chosen_one() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "palette-rows");

    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    // An extension contributes a command the way a plugin does.
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    let ran_for_the_handler = ran.clone();
    workspace.update(&mut cx, |workspace, _cx| {
        std::rc::Rc::make_mut(&mut workspace.plugins.commands).replace(crate::commands::Command {
            id: CommandId::new("pentest.listen").expect("command id"),
            title: "List listeners".into(),
            category: Some("Pentest".into()),
            icon: Some(IconName::Search),
            default_keys: Vec::new(),
            handler: std::rc::Rc::new(
                move |_workspace: &mut Workspace,
                      _invocation: crate::commands::CommandInvocation,
                      _window: &mut Window,
                      _cx: &mut Context<Workspace>| {
                    ran_for_the_handler.set(true);
                },
            ),
        });
    });

    // Open the palette over the window.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open the palette");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let sections = workspace.read_with(&cx, |workspace, _cx| {
        workspace
            .overlays
            .palette
            .as_ref()
            .map(|palette| {
                palette
                    .sections
                    .iter()
                    .map(|section| {
                        (
                            section.heading.to_string(),
                            section
                                .rows
                                .iter()
                                .map(|row| row.id.to_string())
                                .collect::<Vec<String>>(),
                        )
                    })
                    .collect::<Vec<(String, Vec<String>)>>()
            })
            .unwrap_or_default()
    });
    let headings: Vec<&str> = sections
        .iter()
        .map(|(heading, _)| heading.as_str())
        .collect();
    assert!(
        headings.contains(&"Pane") && headings.contains(&"Space"),
        "the core commands are not grouped: {headings:?}"
    );
    assert!(
        headings.contains(&"Pentest"),
        "the extension's category is missing: {headings:?}"
    );
    let core_rows = sections
        .iter()
        .find(|(heading, _)| heading == "Pane")
        .map(|(_, rows)| rows.clone())
        .unwrap_or_default();
    assert!(
        core_rows.iter().any(|id| id == "core.pane.split-right"),
        "the core commands are missing: {core_rows:?}"
    );

    // The palette holds the keyboard: the window's chords do not fire under it.
    let tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .tabs
            .len()
    });
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-shift-t").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .tabs
                .len()
        }),
        tabs,
        "the window's chord fired under the palette"
    );

    // Running the extension's row runs its command and closes the palette.
    let target = sections
        .iter()
        .enumerate()
        .find_map(|(section, (_, rows))| {
            rows.iter()
                .position(|id| id == "pentest.listen")
                .map(|row| (section, row))
        })
        .expect("the extension's row");
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let texts = cx
            .update_window(handle, |_, window, _| {
                gpui_kit::base::test_support::texts(window)
            })
            .expect("window");
        for text in &texts {
            eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
        }

        let image = cx.capture_screenshot(handle).expect("capture");
        image.save(format!("{out}/palette.png")).expect("save");
    }
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.palette_confirm(IndexPath::new(target.1).section(target.0), window, cx);
        });
    })
    .expect("confirm");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(ran.get(), "the extension's command did not run");
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.overlays.palette.is_none()),
        "the palette stayed open"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn palette_new_path_space_and_settings_commands_run() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "palette-run");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let pick = |workspace: &Workspace, id: &str| {
        workspace
            .overlays
            .palette
            .as_ref()
            .and_then(|palette| {
                palette
                    .sections
                    .iter()
                    .enumerate()
                    .find_map(|(section, group)| {
                        group
                            .rows
                            .iter()
                            .position(|row| row.id.as_str() == id)
                            .map(|row| IndexPath::new(row).section(section))
                    })
            })
            .unwrap_or_else(|| panic!("palette has no {id}"))
    };

    let before = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open palette");
    cx.run_until_parked();
    let index = workspace.read_with(&cx, |workspace, _| pick(workspace, "core.space.new-path"));
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.palette_confirm(index, window, cx)
        });
    })
    .expect("run new path space");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len()),
        before + 1,
        "the palette's new path space command did not create a space"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open palette");
    cx.run_until_parked();
    let index = workspace.read_with(&cx, |workspace, _| {
        pick(workspace, "core.app.settings-look")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.palette_confirm(index, window, cx)
        });
    })
    .expect("run settings");
    cx.run_until_parked();
    let section = workspace.read_with(&cx, |workspace, _| {
        workspace
            .overlays
            .settings_panel
            .as_ref()
            .map(|panel| panel.section)
    });
    assert_eq!(
        section,
        Some(SettingsSection::Look),
        "the palette's settings command did not open the settings dialog"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_palette_lists_files_and_spaces_and_acts_on_the_chosen_row() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "palette-context", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open palette");
    cx.run_until_parked();

    let sections = workspace.read_with(&cx, |workspace, _| {
        workspace
            .overlays
            .palette
            .as_ref()
            .map(|palette| {
                palette
                    .sections
                    .iter()
                    .enumerate()
                    .map(|(section, group)| {
                        (
                            group.heading.to_string(),
                            group
                                .rows
                                .iter()
                                .enumerate()
                                .map(|(row, entry)| {
                                    (
                                        entry.title.to_string(),
                                        IndexPath::new(row).section(section),
                                    )
                                })
                                .collect::<Vec<(String, IndexPath)>>(),
                        )
                    })
                    .collect::<Vec<(String, Vec<(String, IndexPath)>)>>()
            })
            .unwrap_or_default()
    });
    let headings: Vec<&str> = sections
        .iter()
        .map(|(heading, _)| heading.as_str())
        .collect();
    assert!(
        headings.contains(&"Files") && headings.contains(&"Spaces"),
        "the palette is missing context sections: {headings:?}"
    );
    let files = sections
        .iter()
        .find(|(heading, _)| heading == "Files")
        .expect("files section");
    assert!(
        files.1.iter().any(|(title, _)| title == "README.md"),
        "the project files are missing: {:?}",
        files.1
    );
    let spaces = sections
        .iter()
        .find(|(heading, _)| heading == "Spaces")
        .expect("spaces section");
    assert!(
        spaces.1.iter().any(|(title, _)| title == "Enumeration")
            && spaces.1.iter().any(|(title, _)| title == "Foothold"),
        "the spaces are missing: {:?}",
        spaces.1
    );

    // Confirming a file row opens that file in the active space.
    let file_index = files
        .1
        .iter()
        .find(|(title, _)| title == "README.md")
        .expect("README row")
        .1;
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.palette_confirm(file_index, window, cx);
        });
    })
    .expect("confirm file");
    cx.run_until_parked();
    let opened = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        (
            tab.title(cx).to_string(),
            workspace.overlays.palette.is_some(),
        )
    });
    assert_eq!(opened.0, "README.md", "the chosen file did not open");
    assert!(!opened.1, "the palette stayed open after confirming a file");

    // Confirming a space row switches to that space.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_palette(window, cx));
    })
    .expect("open palette");
    cx.run_until_parked();
    let space_index = workspace.read_with(&cx, |workspace, _| {
        workspace
            .overlays
            .palette
            .as_ref()
            .and_then(|palette| {
                palette
                    .sections
                    .iter()
                    .enumerate()
                    .find_map(|(section, group)| {
                        group
                            .rows
                            .iter()
                            .position(|row| row.title == "Foothold")
                            .map(|row| IndexPath::new(row).section(section))
                    })
            })
            .expect("Foothold row")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.palette_confirm(space_index, window, cx);
        });
    })
    .expect("confirm space");
    cx.run_until_parked();
    let active = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.active.and_then(|index| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(index)
                .map(|entry| entry.name().to_owned())
        })
    });
    assert_eq!(active.as_deref(), Some("Foothold"));

    let _ = fs::remove_dir_all(&dir);
}
