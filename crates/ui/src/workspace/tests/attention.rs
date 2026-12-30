//! Attention markers, toasts, and bells.

use super::*;

#[test]
fn attention_marks_detail_toasts_and_jumps_across_tabs_and_bells() {
    use std::os::unix::fs::PermissionsExt as _;

    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "attention");
    let log = dir.join("notify.log");
    let script = dir.join("notify.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", log.display()),
    )
    .expect("notify script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = true;
        workspace.notify_program = script.display().to_string();
        cx.notify();
    });
    render_frames(&mut cx, handle, 15);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    })
    .expect("second tab");
    render_frames(&mut cx, handle, 10);

    let (tab0_terminal, tab0, tab1) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert!(entry.tabs.len() >= 2, "the second tab did not open");
        (
            entry.tabs[0].terminals()[0].clone(),
            workspace.active_tab_of(space, cx),
            entry.tabs.len() - 1,
        )
    });
    let _ = tab0;
    assert_eq!(tab1, 1);

    // A command that finished in tab 0 while tab 1 is active marks the space and
    // queues for jumping, but does not send a desktop toast until tab 0 opts in.
    tab0_terminal.update(&mut cx, |_, cx| {
        cx.emit(TerminalEvent::CommandFinished { exit_code: Some(7) });
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let (status, detail, queued) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        (
            entry.status,
            entry.status_detail.clone(),
            workspace.attention.len(),
        )
    });
    assert_eq!(
        status,
        Some(CommandStatus::Failure),
        "a tab that did not opt in did not mark its command outcome"
    );
    assert_eq!(
        detail.as_deref(),
        Some("exit 7"),
        "a tab that did not opt in did not leave a command detail"
    );
    assert_eq!(
        queued, 1,
        "a tab that did not opt in did not queue a command"
    );
    assert_eq!(
        fs::read_to_string(&log).unwrap_or_default(),
        "",
        "a tab that did not opt in sent a desktop toast"
    );

    let notify_item = workspace.update(&mut cx, |workspace, cx| {
        workspace.open_tab_menu(0, point(px(20.0), px(20.0)), cx);
        let menu = workspace.overlays.menu.as_ref().expect("the tab menu");
        let index = menu
            .items
            .iter()
            .position(|item| item.command.as_str() == "core.tab.notify")
            .expect("the tab menu has no notification toggle");
        assert_eq!(menu.items[index].label, "Notify on command finish");
        index
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.run_menu(notify_item, window, cx)
        });
    })
    .expect("opt in from the tab menu");
    render_frames(&mut cx, handle, 5);

    // The opted-in tab notifies when its command finishes.
    tab0_terminal.update(&mut cx, |_, cx| {
        cx.emit(TerminalEvent::CommandFinished { exit_code: Some(7) });
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let (status, detail, queued) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        (
            entry.status,
            entry.status_detail.clone(),
            workspace.attention.len(),
        )
    });
    assert_eq!(status, Some(CommandStatus::Failure));
    assert_eq!(detail.as_deref(), Some("exit 7"));
    assert_eq!(queued, 1, "the finished command was not queued for jumping");
    let menu_labels: Vec<String> = workspace.update(&mut cx, |workspace, cx| {
        workspace.open_tab_menu(0, point(px(20.0), px(20.0)), cx);
        workspace
            .overlays
            .menu
            .as_ref()
            .expect("the tab menu")
            .items
            .iter()
            .map(|item| item.label.to_string())
            .collect()
    });
    assert!(
        menu_labels
            .iter()
            .any(|label| label == "Disable command notifications"),
        "the opted-in tab menu does not offer disabling notifications: {menu_labels:?}"
    );
    workspace.update(&mut cx, |workspace, _cx| workspace.dismiss_overlays());

    // The desktop toast was spawned with the outcome, under the app's name and icon.
    let mut toasted = None;
    for _ in 0..200 {
        let text = fs::read_to_string(&log).unwrap_or_default();
        if text.contains("Command failed") && text.contains("exit 7") {
            toasted = Some(text);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let toast = toasted.expect("no desktop toast for the unfocused command");
    assert!(
        toast.contains("--app-name voidterm"),
        "toast has the wrong app name: {toast}"
    );
    assert!(
        toast.contains("--icon voidterm"),
        "toast has the wrong icon: {toast}"
    );

    // The next-command chord's action jumps back to the finished tab and clears its dot.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.next_attention(window, cx));
    })
    .expect("jump");
    render_frames(&mut cx, handle, 5);
    let (active, status, detail, focused) = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, cx| {
                let space = workspace.spaces.active.expect("a space");
                let active = workspace.active_tab_of(space, cx);
                let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
                (
                    active,
                    entry.status,
                    entry.status_detail.clone(),
                    tab0_terminal.read(cx).is_focused(window),
                )
            })
        })
        .expect("window");
    assert_eq!(active, 0, "the jump did not activate the finished tab");
    assert_eq!(status, None, "the jump did not clear the space dot");
    assert_eq!(detail, None, "the jump did not clear the dot detail");
    assert!(focused, "the jump did not focus the finished terminal");

    // A bell in an unfocused tab routes to its space and tab.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.select_tab(tab1, window, cx));
    })
    .expect("select second tab");
    render_frames(&mut cx, handle, 5);
    tab0_terminal.update(&mut cx, |_, cx| cx.emit(TerminalEvent::Bell));
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let (status, detail, tab_status) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        (
            entry.status,
            entry.status_detail.clone(),
            entry.tabs[0].status,
        )
    });
    assert_eq!(
        status,
        Some(CommandStatus::Alert),
        "bell did not route to the space"
    );
    assert_eq!(detail.as_deref(), Some("bell"));
    assert_eq!(tab_status, Some(CommandStatus::Alert));

    let _ = fs::remove_dir_all(&dir);
}
