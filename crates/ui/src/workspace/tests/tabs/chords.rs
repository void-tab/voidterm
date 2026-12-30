//! Key chords for switching tabs, splitting panes, and moving pane focus.

use super::*;
#[test]
fn the_chords_switch_tabs_and_split_panes_in_the_platforms_spelling() {
    use std::os::unix::fs::PermissionsExt as _;

    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "chords");
    let log = dir.join("lines.log");
    let script = dir.join("fake-shell.sh");
    // The fake shell writes down every line it reads. A line that carries a chord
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
    render_frames(&mut cx, handle, 20);

    // Two more tabs, so the chords have somewhere to go.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.new_tab(window, cx);
        });
    })
    .expect("tabs");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The terminal has the focus, so the chord reaches it before the window does.
    // The window shows the active tab, so that is the terminal to focus.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let active = workspace.active_tab_of(0, cx);
            let terminal = workspace.spaces.set.read(cx).get(0).expect("a space").tabs[active]
                .terminals()
                .first()
                .cloned()
                .expect("a terminal");
            terminal.read(cx).focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus");
    render_frames(&mut cx, handle, 5);

    // The chord for the second tab, in the spelling the platform sends it.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(platform_keystroke("@"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        1,
        "the chord did not switch to the second tab"
    );

    // The same chord, in the spelling the table writes: a platform that keeps the
    // shift reports it that way.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-shift-3").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        2,
        "the chord did not switch to the third tab"
    );
    // Back to the second tab, so the split lands in it.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(platform_keystroke("@"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The chord that splits the pane, in the spelling the platform sends it.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(platform_keystroke("|"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            entry.tabs[1].panes().len()
        }),
        2,
        "the chord did not split the pane"
    );
    // The chord that moves the focus to the pane beside it.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-shift-right").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let focused = workspace.spaces.set.read(cx).get(0).expect("a space").tabs[1]
                .panes()
                .iter()
                .filter_map(|pane| match pane {
                    Pane::Terminal(terminal) => Some(terminal.read(cx).is_focused(window)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(
                focused,
                vec![false, true],
                "the chord did not move the focus to the pane beside it"
            );
        });
    })
    .expect("focus");

    // Ctrl+Shift+Left moves back to the pane on the left; Ctrl+Shift+Right returns.
    for (chord, expected) in [
        ("ctrl-shift-left", [true, false]),
        ("ctrl-shift-right", [false, true]),
    ] {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(chord).expect("chord"), cx);
        })
        .expect("chord");
        cx.run_until_parked();
        render_frames(&mut cx, handle, 5);
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let focused = workspace.spaces.set.read(cx).get(0).expect("a space").tabs[1]
                    .panes()
                    .iter()
                    .map(|pane| match pane {
                        Pane::Terminal(terminal) => terminal.read(cx).is_focused(window),
                        _ => false,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(focused, expected, "{chord} focused the wrong pane");
            });
        })
        .expect("focus");
    }

    // The chord that closes the focused pane.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-shift-x").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            entry.tabs[1].panes().len()
        }),
        1,
        "the chord did not close the pane"
    );

    // The chord that moves to the next tab, in the spelling the platform sends it.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(platform_keystroke("}"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        2,
        "the chord did not move to the next tab"
    );

    // F2 renames the active tab in place; Escape leaves the title alone.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("f2").expect("f2"), cx);
    })
    .expect("f2");
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.renaming.is_some()),
        "F2 did not start a tab rename"
    );
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
    })
    .expect("escape");
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.renaming.is_none()),
        "Escape did not leave the rename"
    );

    // The chords belong to the window: the program never sees them.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);
    let seen = fs::read_to_string(&log).unwrap_or_default();
    assert!(seen.contains("[]"), "the program read no line: {seen:?}");
    assert!(
        seen.lines().all(|line| line == "[]"),
        "a chord reached the program: {seen:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_pane_focus_chords_move_from_a_focused_note_editor() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "pane-focus-note", PROJECT_FILES);
    let mut cx = headless_context();
    cx.update(markdown_editor::init);
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    // Split the document to the right, then split that terminal downward, so
    // there is a pane in every direction from the document.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Horizontal, window, cx);
        });
    })
    .expect("split right");
    cx.run_until_parked();
    let right = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        entry.tabs[workspace.active_tab_of(0, cx)]
            .terminals()
            .first()
            .cloned()
            .expect("the split's terminal")
    });
    cx.update_window(handle, |_, window, cx| {
        right.update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx);
        });
    })
    .expect("split down");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);

    let (editor, terminals) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert_eq!(tab.panes().len(), 3, "the tab holds three panes");
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        (editor, tab.terminals())
    });
    assert_eq!(terminals.len(), 2, "two terminal panes");

    // Give the note editor the keyboard, as clicking the note does.
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    })
    .expect("focus the note");
    render_frames(&mut cx, handle, 5);

    let focused_terminal =
        |workspace: &Entity<Workspace>, cx: &mut HeadlessAppContext, handle: AnyWindowHandle| {
            cx.update_window(handle, |_, window, cx| {
                workspace.read_with(cx, |workspace, cx| {
                    let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
                    entry.tabs[workspace.active_tab_of(0, cx)]
                        .terminals()
                        .into_iter()
                        .find(|terminal| terminal.read(cx).is_focused(window))
                })
            })
            .expect("focused terminal")
        };

    // Right moves out of the note editor to the terminal beside it.
    type_keys(&mut cx, handle, &["ctrl-shift-right"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let first = focused_terminal(&workspace, &mut cx, handle);
    assert!(
        first.is_some(),
        "Ctrl+Shift+Right did not leave the note editor"
    );

    // Down moves to the terminal below, and Up returns.
    type_keys(&mut cx, handle, &["ctrl-shift-down"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let second = focused_terminal(&workspace, &mut cx, handle);
    assert!(
        second.is_some() && second != first,
        "Ctrl+Shift+Down did not move to the terminal below"
    );
    type_keys(&mut cx, handle, &["ctrl-shift-up"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        focused_terminal(&workspace, &mut cx, handle),
        first,
        "Ctrl+Shift+Up did not return to the upper terminal"
    );

    // Left returns the keyboard to the note editor.
    type_keys(&mut cx, handle, &["ctrl-shift-left"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    {
        use gpui_kit::Focusable as _;
        let focused = cx
            .update_window(handle, |_, window, cx| {
                editor.read(cx).focus_handle(cx).is_focused(window)
            })
            .expect("window");
        assert!(
            focused,
            "Ctrl+Shift+Left did not return the keyboard to the note editor"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_shift_f6_focuses_tabs_and_left_right_cycle_and_down_returns_to_page() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "tab-focus");
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.new_tab(window, cx);
        });
    })
    .expect("tabs");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        2,
        "the third tab did not become active"
    );

    type_keys(&mut cx, handle, &["ctrl-shift-f6"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.focus),
        "Ctrl+Shift+F6 did not focus the tab strip"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "focusing the tab strip left the space list focused"
    );
    let focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, _| workspace.focus.is_focused(window))
        })
        .expect("window");
    assert!(
        focused,
        "focusing the tab strip did not give it the keyboard"
    );

    // Right cycles from the last tab to the first, keeping the strip focused.
    type_keys(&mut cx, handle, &["right"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        0,
        "Right did not wrap to the first tab"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.focus),
        "Right lost the tab strip's keyboard"
    );
    // Left cycles back to the last tab, and again to the middle one.
    type_keys(&mut cx, handle, &["left"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        2,
        "Left did not wrap to the last tab"
    );
    type_keys(&mut cx, handle, &["left"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        1,
        "Left did not move to the previous tab"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.focus),
        "Left lost the tab strip's keyboard"
    );

    // A mouse click on another tab selects it and keeps the strip focused.
    let bounds = workspace.read_with(&cx, |workspace, _cx| {
        let offset = workspace.tabs.scroll.offset().x.as_f32();
        let bounds = workspace.tabs.scroll.bounds_for_item(2).expect("third tab");
        (bounds.left().as_f32() + offset + 4.0, bounds.top().as_f32())
    });
    click(&mut cx, handle, bounds.0, bounds.1 + 8.0);
    render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx)),
        2,
        "clicking a tab while the strip is focused did not select it"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.focus),
        "clicking a tab while the strip is focused lost its keyboard"
    );

    // Down returns the keyboard to the tab's page.
    type_keys(&mut cx, handle, &["down"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| !workspace.tabs.focus),
        "Down did not leave the tab strip"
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
        "Down from the tab strip did not focus the tab's page"
    );

    let _ = fs::remove_dir_all(&dir);
}
