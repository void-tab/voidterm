//! Sidebar logo motion and keyboard navigation across sidebar spaces.

use super::*;

#[test]
fn the_sidebar_logo_glides_between_the_rail_and_the_header() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "sidebar-logo-motion", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let shot = |cx: &mut gpui_kit::HeadlessAppContext, name: &str| {
        if let Ok(out) = std::env::var("UI_FRAME_DIR") {
            let image = cx.capture_screenshot(handle).expect("capture");
            image
                .save(format!("{out}/{name}.png"))
                .expect("save the motion frame");
        }
    };
    shot(&mut cx, "logo-open");

    // Collapsing the sidebar moves the mark from the header's resting place to the rail's.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = false;
        cx.notify();
    });
    let mut positions = Vec::new();
    for frame in 0..12 {
        render_frames(&mut cx, handle, 1);
        shot(&mut cx, &format!("logo-collapse-{frame:02}"));
        if let Some(y) = cx
            .update_window(handle, |_, window, _| {
                window
                    .try_find("sidebar-motion-logo")
                    .map(|snapshot| f32::from(snapshot.bounds().origin.y))
            })
            .expect("window")
        {
            positions.push(y);
        }
    }
    assert!(
        positions.len() >= 2,
        "the moving logo was not drawn across the motion: {positions:?}"
    );
    assert!(
        *positions.last().expect("a moving frame") < positions[0],
        "the mark did not glide towards the rail: {positions:?}"
    );

    render_frames(&mut cx, handle, 20);
    shot(&mut cx, "logo-rail");
    let settled = cx
        .update_window(handle, |_, window, _| {
            (
                window.try_find("sidebar-motion-logo").is_some(),
                window.try_find("rail-open-project").is_some(),
            )
        })
        .expect("window");
    assert!(
        !settled.0,
        "the moving logo stayed after the sidebar settled"
    );
    assert!(settled.1, "the folded rail's mark is missing");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_shift_space_opens_meta_then_right_walks_sidebar_spaces_and_terminal() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "spaces-focus", PROJECT_FILES);
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    let initial = workspace
        .read_with(&cx, |workspace, _cx| workspace.spaces.active)
        .expect("an active space");
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Ctrl+Shift+Space did not open the switcher"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "Ctrl+Shift+Space focused the sidebar instead of the switcher"
    );
    let focused = cx
        .update_window(handle, |_, window, cx| {
            workspace.read_with(cx, |workspace, _| workspace.focus.is_focused(window))
        })
        .expect("window");
    assert!(focused, "opening the switcher did not give it the keyboard");

    // Right returns from the switcher to the active space row in the sidebar.
    type_keys(&mut cx, handle, &["right"]);
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Right in the switcher did not close it"
    );
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus),
        Some(crate::sidebar::SpaceFocus::Local(initial)),
        "Right in the switcher did not focus the active space row"
    );

    // Down walks to the next space and shows it; Down wraps around, and Up walks back.
    type_keys(&mut cx, handle, &["down"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.spaces.active),
        Some(1),
        "Down in the space list did not show the next space"
    );
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus),
        Some(crate::sidebar::SpaceFocus::Local(1)),
        "the space list focus did not follow the shown space"
    );
    type_keys(&mut cx, handle, &["down"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.spaces.active),
        Some(0),
        "Down in the space list did not wrap"
    );
    type_keys(&mut cx, handle, &["up"]);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.spaces.active),
        Some(1),
        "Up in the space list did not wrap backwards"
    );

    // Left from a focused space row opens the switcher.
    type_keys(&mut cx, handle, &["left"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Left from the space list did not open the switcher"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "opening the switcher left the space list focused"
    );

    // Right closes the switcher back to the project sidebar, and Right again returns to the
    // terminal pane.
    type_keys(&mut cx, handle, &["right"]);
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.switcher.visible),
        "Right in the switcher did not close it"
    );
    assert_eq!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus),
        Some(crate::sidebar::SpaceFocus::Local(1)),
        "Right in the switcher did not return focus to the active space row"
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

    // Enter on the focused active space row also returns the keyboard to the terminal.
    type_keys(&mut cx, handle, &["ctrl-shift-space"]);
    type_keys(&mut cx, handle, &["right"]);
    type_keys(&mut cx, handle, &["enter"]);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.tabs.sidebar_focus.is_none()),
        "Enter on the focused active space row did not leave it"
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
        "Enter on the focused active space row did not return the keyboard to the terminal pane"
    );

    let _ = fs::remove_dir_all(&dir);
}
