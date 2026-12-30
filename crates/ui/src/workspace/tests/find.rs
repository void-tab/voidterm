//! Terminal find bar.

use super::*;

#[test]
fn the_search_command_opens_the_find_bar_in_the_focused_terminal() {
    let dir = temp_project("voidterm-window", "search-command", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    // A terminal tab to search in.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let space = workspace.spaces.active.expect("a space");
            workspace.add_tab_for_space(space, window, cx);
        });
    })
    .expect("open a terminal");
    cx.run_until_parked();

    // The terminal the command acts on: the focused one.
    let terminal = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .focused_terminal(window, cx)
                    .expect("a focused terminal")
            })
        })
        .expect("window");

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let id = crate::workspace::menus::core_id("core.terminal.search");
            let invocation = crate::commands::CommandInvocation {
                args: serde_json::Value::Null,
                context: plugin::contribution::CommandContext::default(),
            };
            // The handler takes the whole workspace, so the call borrows a clone of the
            // registry rather than the workspace's own.
            let registry = workspace.core_commands.clone();
            let result = registry.invoke(&id, invocation, workspace, window, cx);
            result.expect("the command runs");
        });
    })
    .expect("run the command");
    cx.run_until_parked();

    let open = terminal.read_with(&cx, |view, _| view.is_searching());
    assert!(open, "the command did not open the find bar");

    // The command toggles: a second press closes the bar it opened.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let id = crate::workspace::menus::core_id("core.terminal.search");
            let invocation = crate::commands::CommandInvocation {
                args: serde_json::Value::Null,
                context: plugin::contribution::CommandContext::default(),
            };
            let registry = workspace.core_commands.clone();
            let result = registry.invoke(&id, invocation, workspace, window, cx);
            result.expect("the command runs");
        });
    })
    .expect("run the command again");
    cx.run_until_parked();

    let closed = terminal.read_with(&cx, |view, _| !view.is_searching());
    assert!(closed, "the command did not close the find bar");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_find_chord_opens_the_terminals_find_bar_and_never_reaches_the_program() {
    use std::os::unix::fs::PermissionsExt as _;

    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "find-chord");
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

    // The chord is the window's: it opens the find bar and never reaches the program.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-f").expect("chord"), cx);
    })
    .expect("chord");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let terminal = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0]
            .terminals()
            .first()
            .cloned()
            .expect("a terminal")
    });
    assert!(
        terminal.read_with(&cx, |view, _| view.is_searching()),
        "the chord did not open the find bar"
    );

    // Close the bar, so the terminal takes the keyboard back, and send a line.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
    })
    .expect("escape");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let seen = fs::read_to_string(&log).unwrap_or_default();
    assert!(seen.contains("[]"), "the program read no line: {seen:?}");
    assert!(
        !seen.contains('\u{6}'),
        "the chord reached the program: {seen:?}"
    );

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}
