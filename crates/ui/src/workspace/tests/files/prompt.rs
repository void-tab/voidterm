//! The file prompt: what it lists and how it opens files.

use super::*;

#[test]
fn the_file_prompt_lists_the_project_directory_and_opens_the_highlighted_file() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "file-prompt", PROJECT_FILES);
    fs::write(dir.join("payload.sh"), "echo one\n").expect("the file");
    fs::create_dir_all(dir.join("scripts")).expect("the scripts");
    fs::write(dir.join("scripts/scan.sh"), "echo two\n").expect("the script");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The prompt opens in the project directory, and lists what is in it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_file_prompt(window, cx);
        });
    })
    .expect("open the prompt");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, _cx| {
        let prompt = workspace.overlays.file_prompt.as_ref().expect("the prompt");
        assert_eq!(prompt.root, dir, "the prompt did not start in the project");
        let names = prompt_names(workspace);
        assert!(names.contains(&"payload.sh".to_owned()), "{names:?}");
        assert!(names.contains(&"scripts".to_owned()), "{names:?}");
        assert!(
            !names.iter().any(|name| name.starts_with('.')),
            "a hidden file is listed: {names:?}"
        );
    });

    // Typing narrows the list to the files that match.
    for key in ["p", "a", "y"] {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).expect("key"), cx);
        })
        .expect("type");
        cx.run_until_parked();
    }
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, _cx| {
        let names = prompt_names(workspace);
        assert_eq!(names, vec!["payload.sh".to_owned()], "{names:?}");
        assert_eq!(
            workspace
                .overlays
                .file_prompt
                .as_ref()
                .expect("the prompt")
                .selected,
            None,
            "the list highlighted a row the user did not ask for"
        );
    });

    // Down highlights the first row, and Enter opens the file it holds.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("down").expect("down"), cx);
    })
    .expect("down");
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, _cx| {
        assert_eq!(
            workspace
                .overlays
                .file_prompt
                .as_ref()
                .expect("the prompt")
                .selected,
            Some(0),
            "the list did not highlight a row"
        );
    });

    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, cx| {
        assert!(
            workspace.overlays.file_prompt.is_none(),
            "the prompt stayed open over the file"
        );
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "payload.sh");
    });

    // A directory is a step deeper: the field names it and the list shows what is inside.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_file_prompt(window, cx);
        });
    })
    .expect("open the prompt");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    for key in ["s", "c", "r"] {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).expect("key"), cx);
        })
        .expect("type");
        cx.run_until_parked();
    }
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, cx| {
        let prompt = workspace.overlays.file_prompt.as_ref().expect("the prompt");
        assert_eq!(
            prompt.input.read(cx).value().to_string(),
            "scripts/",
            "the field does not name the directory"
        );
        let names = prompt_names(workspace);
        assert_eq!(names, vec!["scan.sh".to_owned()], "{names:?}");
    });

    // Enter in the directory opens the file the list holds.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, cx| {
        assert!(
            workspace.overlays.file_prompt.is_none(),
            "the prompt stayed open"
        );
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "scan.sh");
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_file_prompt_starts_in_the_focused_path_space() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "file-prompt-space", PROJECT_FILES);
    let scripts = dir.join("scripts");
    fs::create_dir_all(&scripts).expect("the scripts");
    fs::write(scripts.join("scan.sh"), "echo two\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // A path space rooted in the scripts directory, and the space that is focused.
    let index = cx.update(|cx| {
        let index = workspace.read(cx).spaces.set.read(cx).len();
        workspace.update(cx, |workspace, cx| {
            workspace.spaces.set.update(cx, |spaces, _| {
                spaces.push(SpaceEntry::path(scripts.clone(), "scripts".to_owned()));
            });
        });
        index
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.activate(index, window, cx);
            workspace.open_file_prompt(window, cx);
        });
    })
    .expect("open the prompt");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, _cx| {
        let prompt = workspace.overlays.file_prompt.as_ref().expect("the prompt");
        assert_eq!(
            prompt.root, scripts,
            "the prompt did not start in the focused path space"
        );
        let names = prompt_names(workspace);
        assert_eq!(names, vec!["scan.sh".to_owned()], "{names:?}");
    });

    let _ = fs::remove_dir_all(&dir);
}
