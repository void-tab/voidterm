//! Terminal mode: launching, the folded sidebar, and command status marks.

use super::*;

#[test]
fn opening_without_a_project_starts_terminal_mode() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "picker-empty", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    workspace.update(&mut cx, |workspace, cx| {
        assert!(workspace.project.is_none());
        assert!(workspace.overlays.new_project.is_none());
        assert_eq!(workspace.spaces.set.read(cx).len(), 1);
        assert_eq!(
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .root(),
            dir.as_path()
        );
        assert!(workspace.document(0, cx).is_none());
        // Terminal mode has no project tree to show: the window starts with the
        // sidebar folded into its strip.
        assert!(!workspace.sidebar_visible);
        cx.notify();
    });
    render_frames(&mut cx, handle, 5);
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, height) = image.dimensions();
    assert!(width >= 1280 && height >= 800);

    // Terminal mode still draws the folded sidebar's strip and the shell grid. The headless
    // window has no desktop behind it, so a chrome opacity below 100% is composited over
    // black.
    let chrome = crate::theme::chrome();
    let channel = |value: f32| (value * chrome.a * 255.0).round() as u8;
    let expected = [channel(chrome.r), channel(chrome.g), channel(chrome.b)];
    let pixel = image.get_pixel(20, height / 2).0;
    assert!(
        pixel[0].abs_diff(expected[0]) <= 2
            && pixel[1].abs_diff(expected[1]) <= 2
            && pixel[2].abs_diff(expected[2]) <= 2,
        "terminal mode did not draw the folded sidebar: got {:?}, expected {expected:?}",
        [pixel[0], pixel[1], pixel[2]]
    );
    let background = crate::theme::content();
    let background = [
        (background >> 16) as u8,
        (background >> 8) as u8,
        background as u8,
    ];
    // The strip is 44 px wide: the panel starts right after it, where the wide sidebar
    // would have been.
    let pixel = image.get_pixel(100, height / 2).0;
    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        background,
        "terminal mode did not fold the sidebar away"
    );
    let pixel = image.get_pixel(width / 2, height - 100).0;
    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        background,
        "terminal mode did not paint the shell grid"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_single_terminal_path_space_follows_the_shell_cwd() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("voidterm-window", "cwd-follow");
    let target = dir.join("nested/target");
    fs::create_dir_all(&target).expect("target dir");
    let script = dir.join("fake-shell.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '\\033]7;file://{}\\007'\nsleep 5\n",
            target.display()
        ),
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) = open_workspace_window(
        &mut cx,
        &dir,
        &script.display().to_string(),
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
    );

    let start_name = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .name()
            .to_owned()
    });
    assert_ne!(start_name, "target");

    cx.run_until_parked();
    render_frames(&mut cx, handle, 30);

    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        assert!(!entry.is_topical());
        assert_eq!(entry.name(), "target");
        assert_eq!(entry.root(), target.as_path());
        assert_eq!(
            entry.swatch(),
            crate::theme::swatch(&target.display().to_string()),
            "following the cwd recolors the space after the directory"
        );
        // The space follows the shell; the header counts no project, so it names the
        // product instead.
        let title = workspace.header_title(cx);
        assert_eq!(
            title, "voidterm",
            "terminal mode must not name a project it does not have"
        );
    });
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn closing_a_path_spaces_last_tab_opens_a_fresh_shell() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "close-last-tab");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_tab(0, window, cx));
    })
    .expect("close the last tab");

    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        assert_eq!(entry.tabs.len(), 1, "the path space was left without a tab");
        assert_eq!(
            entry.tabs[0].terminals().len(),
            1,
            "the path space's only tab is not a terminal"
        );
        assert_eq!(
            workspace.active_tab_of(0, cx),
            0,
            "the window does not show the fresh shell"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_fresh_window_opens_with_the_sidebar_folded_in_terminal_mode() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "terminal-folded");

    let mut cx = headless_context();
    // The launch directory is a plain one: the window opens in terminal mode.
    let (_handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    // Terminal mode has no project tree to show, so a fresh window starts with the
    // sidebar folded into its strip.
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.sidebar_visible),
        "terminal mode opened with the sidebar showing"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_unfocused_command_finish_marks_the_space_until_focus_returns() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "command-status");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    // The mark is drawn in the sidebar, so the window shows it.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let terminal = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .active_terminal(workspace.active_tab_of(0, cx))
            .expect("a terminal")
    });
    terminal.update(&mut cx, |_, cx| {
        cx.emit(TerminalEvent::CommandFinished { exit_code: Some(1) });
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let (status, tab_status) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let active = workspace.active_tab_of(0, cx);
        (entry.status, entry.tabs[active].status)
    });
    assert_eq!(status, Some(CommandStatus::Failure));
    assert_eq!(tab_status, Some(CommandStatus::Failure));
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let error = crate::theme::error();
    let error = [(error >> 16) as u8, (error >> 8) as u8, error as u8];
    let (width, height) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let sidebar = (crate::theme::SIDEBAR_WIDTH * scale) as u32;
    let marked = (0..height).any(|y| {
        (0..sidebar).any(|x| {
            let pixel = image.get_pixel(x, y).0;
            [pixel[0], pixel[1], pixel[2]] == error
        })
    });
    assert!(marked, "the failed command did not paint a red sidebar dot");

    // The tab that ran the command carries the same mark.
    let strip = (crate::theme::TAB_STRIP_HEIGHT * scale) as u32;
    let tab_marked = (0..strip).any(|y| {
        (sidebar..width).any(|x| {
            let pixel = image.get_pixel(x, y).0;
            [pixel[0], pixel[1], pixel[2]] == error
        })
    });
    assert!(tab_marked, "the failed command did not paint a red tab dot");

    // Focusing the terminal is what clears the dot, not a later command.
    terminal.update(&mut cx, |_, cx| cx.emit(TerminalEvent::Focused));
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let (status, tab_status) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let active = workspace.active_tab_of(0, cx);
        (entry.status, entry.tabs[active].status)
    });
    assert_eq!(status, None);
    assert_eq!(tab_status, None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_command_finished_while_the_document_has_focus_marks_its_space() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_project("voidterm-window", "shell-command-status", PROJECT_FILES);
    let script = dir.join("fake-shell.sh");
    fs::write(
        &script,
        "#!/bin/sh\n\
         n=\"$VOIDTERM_MARKER_NONCE\"\n\
         printf '\\033]133;A;vtn=%s\\007' \"$n\"\n\
         printf '\\033]133;C;vtn=%s\\007' \"$n\"\n\
         printf 'oops\\n'\n\
         printf '\\033]133;D;3;vtn=%s\\007' \"$n\"\n\
         exec sleep 60\n",
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) = open_workspace_window(
        &mut cx,
        &dir,
        script.to_str().expect("utf-8 shell path"),
        WorkspaceKind::Project,
        TEST_WINDOW_SIZE,
    );
    cx.run_until_parked();
    // The document tab has focus, so the command runs with its terminal unfocused.
    render_frames(&mut cx, handle, 20);

    let (status, tab_status) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let terminal = entry.terminal_tab(None).expect("a terminal tab");
        (entry.status, entry.tabs[terminal].status)
    });
    assert_eq!(status, Some(CommandStatus::Failure));
    assert_eq!(tab_status, Some(CommandStatus::Failure));

    let _ = fs::remove_dir_all(&dir);
}
