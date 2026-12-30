//! Splitting a tab: pane geometry, the focus ring, and rounded edges.

use super::*;
#[test]
fn splitting_a_terminal_tab_gives_each_pane_the_full_grid_height() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "split", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Open the terminal tab, then split it downward.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let index = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        workspace.set_active_tab(space, index);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx);
        });
    })
    .expect("split");
    render_frames(&mut cx, handle, 30);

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
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        image
            .save(format!("{out}/split-tab.png"))
            .expect("save the split tab");
    }

    // Both panes paint their grid, top and bottom.
    let background = crate::theme::content();
    let background = [
        (background >> 16) as u8,
        (background >> 8) as u8,
        background as u8,
    ];
    for y in [height / 4, height - height / 4] {
        let pixel = image.get_pixel(width / 2, y).0;
        assert_eq!(
            [pixel[0], pixel[1], pixel[2]],
            background,
            "the pane at y={y} collapsed instead of filling the split"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_focused_pane_in_a_split_wears_the_accent_ring() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "split-focus", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Open the terminal tab and split it downward; the split's new pane takes focus.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let index = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        workspace.set_active_tab(space, index);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx);
        });
    })
    .expect("split");
    render_frames(&mut cx, handle, 30);

    let terminals = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let active = workspace.active_tab_of(0, cx);
        entry.tabs[active].terminals()
    });
    assert_eq!(terminals.len(), 2, "the tab is split in two");

    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    /// Pixel count, mean y, and image height of the accent-colored ring.
    macro_rules! accent_ring {
        ($image:expr) => {{
            let image = &$image;
            let (width, height) = image.dimensions();
            let (mut count, mut sum_y) = (0u64, 0u64);
            for y in 0..height {
                for x in 0..width {
                    let pixel = image.get_pixel(x, y).0;
                    if [pixel[0], pixel[1], pixel[2]] == accent {
                        count += 1;
                        sum_y += u64::from(y);
                    }
                }
            }
            (count, sum_y / count.max(1), u64::from(height))
        }};
    }

    // The headless window starts inactive: the focused pane's ring is faded, not the
    // full accent.
    let image = cx.capture_screenshot(handle).expect("capture");
    let (faded, _, _) = accent_ring!(image);
    assert_eq!(
        faded, 0,
        "an inactive window should fade its focus ring, but it painted {faded} accent pixels"
    );

    // Activating the window restores the full accent ring.
    activate_window(&mut cx, handle);
    render_frames(&mut cx, handle, 5);

    // The pane split() created takes focus, and it is the lower one.
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let (count, center_y, height) = accent_ring!(image);
    assert!(
        count > 100 && center_y * 2 > height,
        "the focused lower pane should carry the accent ring: {count} accent pixels centered at y={center_y} of {height}"
    );

    // Focus the upper pane: the ring follows it.
    let upper = terminals[0].clone();
    cx.update_window(handle, |_, window, cx| {
        upper.update(cx, |view, cx| view.focus_handle(cx).focus(window, cx));
    })
    .expect("focus the upper pane");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let (count, center_y, height) = accent_ring!(image);
    assert!(
        count > 100 && center_y * 2 < height,
        "the focused upper pane should carry the accent ring: {count} accent pixels centered at y={center_y} of {height}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_focused_pane_rounds_the_corners_that_touch_the_panel_edge() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "split-corners", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    activate_window(&mut cx, handle);

    // Open the terminal tab and split it downward; the split's new pane takes focus.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let index = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        workspace.set_active_tab(space, index);
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx);
        });
    })
    .expect("split");
    render_frames(&mut cx, handle, 30);

    let terminals = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let active = workspace.active_tab_of(0, cx);
        entry.tabs[active].terminals()
    });
    assert_eq!(terminals.len(), 2, "the tab is split in two");

    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    /// Accent-colored pixels inside a logical-pixel rectangle of the window.
    macro_rules! accent_in {
        ($image:expr, $scale:expr, $x0:expr, $y0:expr, $x1:expr, $y1:expr) => {{
            let (width, height) = $image.dimensions();
            let scale = $scale;
            let x0 = ((($x0) * scale).round() as u32).min(width);
            let y0 = ((($y0) * scale).round() as u32).min(height);
            let x1 = ((($x1) * scale).round() as u32).min(width);
            let y1 = ((($y1) * scale).round() as u32).min(height);
            let mut count = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let pixel = $image.get_pixel(x, y).0;
                    if [pixel[0], pixel[1], pixel[2]] == accent {
                        count += 1;
                    }
                }
            }
            count
        }};
    }
    let capture = |cx: &mut HeadlessAppContext, name: &str| {
        let image = cx.capture_screenshot(handle).expect("capture");
        if let Ok(out) = std::env::var("UI_FRAME_DIR") {
            image
                .save(format!("{out}/{name}.png"))
                .expect("save the split corners");
        }
        image
    };

    let image = capture(&mut cx, "split-corners-upper");
    let scale = image.width() as f32 / 1280.0;
    // The panel the panes live in, and the seam between them.
    let left = crate::theme::SIDEBAR_WIDTH;
    let top = crate::theme::TAB_STRIP_HEIGHT;
    let right = 1280.0 - crate::theme::PANEL_MARGIN;
    let bottom = 800.0 - crate::theme::PANEL_MARGIN;
    let radius = crate::theme::PANEL_RADIUS;
    let pane_height = (bottom - top - DIVIDER_SIZE) / 2.0;
    let seam = top + pane_height;
    let inside_corner = radius / 4.0;

    // The upper pane holds focus: its top corners are on the panel's edge, so the ring turns
    // them; its bottom corners meet the split, so they stay square.
    let upper = terminals[0].clone();
    cx.update_window(handle, |_, window, cx| {
        upper.update(cx, |view, cx| view.focus_handle(cx).focus(window, cx));
    })
    .expect("focus the upper pane");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    let image = capture(&mut cx, "split-corners-upper");
    for (x0, x1) in [(left, left + inside_corner), (right - inside_corner, right)] {
        assert_eq!(
            accent_in!(image, scale, x0, top, x1, top + inside_corner),
            0,
            "the upper pane squares the panel's top corner at x={x0}"
        );
    }
    assert!(
        accent_in!(image, scale, left, top, left + radius, top + radius) > 0,
        "the upper pane's ring does not follow the panel's top-left arc"
    );
    assert!(
        accent_in!(image, scale, left, seam - 2.0, left + 2.0, seam) > 0,
        "the upper pane rounds the corner it shares with the split"
    );

    // The lower pane holds focus: the bottom corners are on the panel's edge and the top
    // corner it shares with the split stays square.
    let lower = terminals[1].clone();
    cx.update_window(handle, |_, window, cx| {
        lower.update(cx, |view, cx| view.focus_handle(cx).focus(window, cx));
    })
    .expect("focus the lower pane");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 10);
    let image = capture(&mut cx, "split-corners-lower");
    for (x0, x1) in [(left, left + inside_corner), (right - inside_corner, right)] {
        assert_eq!(
            accent_in!(image, scale, x0, bottom - inside_corner, x1, bottom),
            0,
            "the lower pane squares the panel's bottom corner at x={x0}"
        );
    }
    assert!(
        accent_in!(image, scale, left, bottom - radius, left + radius, bottom) > 0,
        "the lower pane's ring does not follow the panel's bottom-left arc"
    );
    assert!(
        accent_in!(
            image,
            scale,
            left,
            seam + DIVIDER_SIZE,
            left + 2.0,
            seam + DIVIDER_SIZE + 2.0
        ) > 0,
        "the lower pane rounds the corner it shares with the split"
    );

    let _ = fs::remove_dir_all(&dir);
}
