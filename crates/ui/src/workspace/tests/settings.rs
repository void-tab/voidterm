//! Settings dialog, variables, and theme changes.

use super::*;

#[test]
fn the_settings_dialog_offers_the_terminal_text_size() {
    let dir = temp_project("voidterm-window", "settings-font-size", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_settings(window, cx));
    })
    .expect("open the settings");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture the settings");
        image
            .save(format!("{out}/settings-look.png"))
            .expect("save settings screenshot");
    }

    cx.update_window(handle, |_, window, _| {
        window.try_find(SharedString::from("settings-font-size"))
    })
    .expect("window")
    .expect("the settings offer the terminal's text size");
    workspace.read_with(&cx, |workspace, _| {
        let panel = workspace
            .overlays
            .settings_panel
            .as_ref()
            .expect("the settings panel is open");
        assert_eq!(panel.section, SettingsSection::Look);
        assert!(panel.font_size_value > 0.0);
    });

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_variables_page_shows_a_variable_and_keeps_what_is_typed() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "variables-page", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    // A plugin declares a variable the project keeps.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let declaration = plugin::variables::VariableDeclaration::new(
                "lhost",
                plugin::variables::VariableKind::String,
            );
            workspace
                .variables
                .define(&declaration, Some("dev.test.vars"))
                .expect("define");
            workspace.open_settings_at(SettingsSection::Variables, window, cx);
        });
    })
    .expect("open the settings");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The page shows the variable the plugin declared.
    let row = cx
        .update_window(handle, |_, window, _| {
            window.try_find(("variable-row", 0usize))
        })
        .expect("window")
        .expect("the page shows the variable");
    assert!(row.visible(), "the variable is not drawn");
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture variables");
        image
            .save(format!("{out}/settings-variables.png"))
            .expect("save variables screenshot");
    }

    // The editor of the variable takes the keyboard.
    let editor = workspace
        .read_with(&cx, |workspace, _cx| {
            workspace
                .overlays
                .settings_panel
                .as_ref()
                .and_then(|panel| panel.variable_inputs.get("lhost").cloned())
        })
        .expect("the editor of the variable");
    cx.update_window(handle, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    })
    .expect("focus");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    for key in ["1", "0", ".", "0", ".", "0", ".", "1"] {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).expect("key"), cx);
        })
        .expect("key");
        cx.run_until_parked();
    }
    render_frames(&mut cx, handle, 5);

    // What was typed is the value the project keeps.
    let value = workspace.read_with(&cx, |workspace, _cx| {
        workspace
            .variables
            .get("lhost")
            .map(|variable| variable.value.to_text())
    });
    assert_eq!(value.as_deref(), Some("10.0.0.1"));

    // And it is on disk, in the project's own state file.
    let text = fs::read_to_string(dir.join(".voidterm/vars.toml")).expect("the variables file");
    assert!(text.contains("10.0.0.1"), "{text}");

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_theme_change_restyles_the_terminals_of_every_window() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the theme broadcast check");
        return;
    }

    // Two projects: each window holds its own terminals, so only the palette broadcast
    // reaches the window that did not change the theme. Sharing one project would hide
    // the bug, because both windows would then hold the same terminal panes.
    let first = temp_project("voidterm-theme", "first", PROJECT_FILES);
    let second = temp_project("voidterm-theme", "second", PROJECT_FILES);
    let mut cx = headless_context();
    let (first_handle, first_workspace) = rooted_project_window(&mut cx, &first);
    let (second_handle, second_workspace) = rooted_project_window(&mut cx, &second);
    for (handle, workspace) in [
        (first_handle, &first_workspace),
        (second_handle, &second_workspace),
    ] {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
        })
        .expect("terminal tab");
    }
    cx.run_until_parked();
    render_frames(&mut cx, second_handle, 5);

    // A color no preset uses: the window that did not change the theme has to paint it.
    let mut theme = Theme::preset(ThemePreset::Light);
    theme.content = 0x00ff00;
    cx.update_window(first_handle, |_, window, cx| {
        first_workspace.update(cx, |workspace, cx| {
            workspace.apply_palette(theme, window, cx)
        });
    })
    .expect("apply the theme");

    render_frames(&mut cx, second_handle, 3);
    let image = cx.capture_screenshot(second_handle).expect("capture");
    let (width, height) = image.dimensions();
    let pixel = image.get_pixel(width / 2, height - 100).0;

    // The active palette is the app's: put the window's own back before asserting, so a
    // failed check cannot leave the next test on this thread painting with this palette.
    cx.update_window(first_handle, |_, window, cx| {
        let restore = first_workspace
            .read(cx)
            .settings
            .theme
            .resolve(is_dark_appearance(window.appearance()));
        first_workspace.update(cx, |workspace, cx| {
            workspace.apply_palette(restore, window, cx)
        });
    })
    .expect("restore the palette");

    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        [0, 255, 0],
        "the other window's terminal kept the theme it was last given"
    );

    let _ = fs::remove_dir_all(&first);
    let _ = fs::remove_dir_all(&second);
}
