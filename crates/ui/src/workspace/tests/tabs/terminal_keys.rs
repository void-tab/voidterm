//! Tab keys that must reach the terminal instead of moving focus.

use super::*;
#[test]
fn tab_keys_reach_the_terminal_instead_of_moving_focus() {
    use std::os::unix::fs::PermissionsExt as _;

    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_dir("voidterm-window", "terminal-tab");
    let key = dir.join("key.bin");
    let ready = dir.join("ready");
    let script = dir.join("fake-shell.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nstty raw -echo\n: > {}\ndd bs=1 count=4 of={} 2>/dev/null\n",
            ready.display(),
            key.display()
        ),
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    // Rooted as the app roots a window, so the root's Tab focus traversal is in play.
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(TEST_WINDOW_SIZE, {
            let dir = dir.clone();
            let script = script.display().to_string();
            let slot = slot.clone();
            move |window, cx| {
                let workspace =
                    cx.new(|cx| Workspace::with_shell_in(&script, None, &dir, window, cx));
                *slot.borrow_mut() = Some(workspace.clone());
                crate::workspace::window::workspace_root(workspace, window, cx)
            }
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    let workspace: Entity<Workspace> = slot.borrow().clone().expect("workspace");
    cx.run_until_parked();

    let mut started = false;
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        if ready.exists() {
            started = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(started, "the shell did not start");

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let terminal = workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .tabs
                .iter()
                .flat_map(|tab| tab.terminals())
                .next()
                .expect("a terminal");
            terminal.read(cx).focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus");
    render_frames(&mut cx, handle, 5);

    cx.update_window(handle, |_, window, cx| {
        for (key, modifiers) in [
            (
                "tab",
                gpui_kit::Modifiers {
                    shift: false,
                    ..gpui_kit::Modifiers::none()
                },
            ),
            (
                "tab",
                gpui_kit::Modifiers {
                    shift: true,
                    ..gpui_kit::Modifiers::none()
                },
            ),
        ] {
            window.dispatch_event(
                PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: Keystroke {
                        modifiers,
                        key: key.to_owned(),
                        key_char: None,
                    },
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
    })
    .expect("keys");
    cx.run_until_parked();

    let mut received = Vec::new();
    for _ in 0..200 {
        render_frames(&mut cx, handle, 1);
        if let Ok(bytes) = fs::read(&key)
            && !bytes.is_empty()
        {
            received = bytes;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        received, b"\t\x1b[Z",
        "the shell did not receive the Tab and Shift+Tab keys"
    );
    let _ = fs::remove_dir_all(&dir);
}
