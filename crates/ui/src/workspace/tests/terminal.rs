//! Terminal pane background and tab tint.

use super::*;

#[test]
fn an_elevated_terminal_tints_only_its_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the elevated tab tint check");
        return;
    }

    let dir = temp_dir("voidterm-elevated", "tab");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = false;
        cx.notify();
    });
    render_frames(&mut cx, handle, 5);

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
    terminal.update(&mut cx, |terminal, cx| {
        terminal.set_elevated_for_test(true, cx);
    });
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, height) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let strip = (crate::theme::TAB_STRIP_HEIGHT * scale) as u32;
    let tint = crate::theme::elevated_tab();
    let tint = [(tint >> 16) as u8, (tint >> 8) as u8, tint as u8];
    let painted = (0..strip).any(|y| {
        (0..width).any(|x| {
            let pixel = image.get_pixel(x, y).0;
            [pixel[0], pixel[1], pixel[2]] == tint
        })
    });
    assert!(painted, "the elevated tab did not paint the muted red tint");

    // The terminal grid keeps the content background: only the tab changed color.
    let content = crate::theme::content();
    let content = [(content >> 16) as u8, (content >> 8) as u8, content as u8];
    let pixel = image.get_pixel(width / 2, height - 100).0;
    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        content,
        "the elevated tab tinted the terminal background"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_tui_painted_background_follows_onto_the_pane_padding_and_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("voidterm-window", "tui-background");
    let script = dir.join("tui-shell.sh");
    fs::write(
        &script,
        concat!(
            "#!/bin/sh\n",
            "printf '\\033[48;2;20;8;14m'\n",
            "i=0\n",
            "while [ \"$i\" -lt 100 ]; do\n",
            "    printf '%300s\\n' ''\n",
            "    i=$((i + 1))\n",
            "done\n",
            "sleep 5\n",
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
    cx.run_until_parked();
    let terminal = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).unwrap().tabs[0]
            .terminals()
            .into_iter()
            .next()
            .expect("a terminal")
    });
    let initial = terminal.read_with(&cx, |view, _| view.background_color());
    for _ in 0..100 {
        render_frames(&mut cx, handle, 5);
        if terminal.read_with(&cx, |view, _| view.background_color()) != initial {
            break;
        }
    }
    // The test runner may itself be root (container jobs), which rightly marks the
    // shell elevated and overrides the tab fill; this test checks the background path.
    terminal.update(&mut cx, |view, cx| view.set_elevated_for_test(false, cx));
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let fill = terminal
        .read_with(&cx, |view, _| view.background_color())
        .to_rgb();
    let fill = [
        (fill.r * 255.0).round() as u8,
        (fill.g * 255.0).round() as u8,
        (fill.b * 255.0).round() as u8,
    ];
    assert_eq!(
        fill,
        [0x14, 0x08, 0x0e],
        "the painted background did not arrive"
    );

    let image = cx.capture_screenshot(handle).expect("capture");
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        image
            .save(format!("{out}/terminal-background.png"))
            .expect("save the terminal background");
    }
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let expected = [0x14, 0x08, 0x0e];
    let pixel = |x: f32, y: f32| {
        let p = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        [p[0], p[1], p[2]]
    };
    let left = crate::theme::SIDEBAR_RAIL_WIDTH;
    let top = crate::theme::TAB_STRIP_HEIGHT;
    let right = 1280.0 - crate::theme::PANEL_MARGIN;
    let bottom = 800.0 - crate::theme::PANEL_MARGIN;

    // The padding around the grid and the grid itself follow the background the program
    // selected; a whole-tab terminal wears no pane header.
    assert_eq!(pixel(1200.0, top + 17.0), expected, "pane top padding");
    assert_eq!(pixel(left + 8.0, 400.0), expected, "horizontal padding");
    assert_eq!(pixel(640.0, top + 34.0 + 4.0), expected, "vertical padding");
    assert_eq!(pixel(640.0, 400.0), expected, "grid");
    assert_eq!(pixel(right - 17.0, 400.0), expected, "right canvas gap");
    assert_eq!(pixel(640.0, bottom - 9.0), expected, "bottom canvas gap");

    // The active tab wears the same page background, and the pane keeps the panel's arcs.
    let mut in_strip = 0_usize;
    for y in 0..(top * scale) as u32 {
        for x in 0..width {
            let p = image.get_pixel(x, y).0;
            if [p[0], p[1], p[2]] == expected {
                in_strip += 1;
            }
        }
    }
    assert!(
        in_strip > 100,
        "active tab did not follow the background: {in_strip}"
    );
    for (corner, outside) in [(right - 1.0, right + 2.0), (left + 1.0, left - 2.0)] {
        let p = image.get_pixel(corner as u32, (bottom - 1.0) as u32).0;
        let c = image.get_pixel(outside as u32, (bottom - 1.0) as u32).0;
        assert_eq!(
            [p[0], p[1], p[2]],
            [c[0], c[1], c[2]],
            "the terminal background squares the panel corner at ({corner}, {})",
            bottom - 1.0
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
