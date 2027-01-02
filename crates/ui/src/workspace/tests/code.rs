//! Code tabs, markdown raw mode, and file-size guards.

use super::*;

#[test]
fn a_file_opened_in_a_code_tab_is_edited_on_disk() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code", PROJECT_FILES);
    let file = dir.join("payload.sh");
    fs::write(&file, "echo one\n").expect("the file");

    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The file opens in its own tab, and the editor holds the file's text.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();

    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "payload.sh");
        let Some(view) = tab.panes().into_iter().find_map(|pane| match pane {
            Pane::Code(view) => Some(view),
            _ => None,
        }) else {
            panic!("the tab holds no code pane");
        };
        assert_eq!(
            view.read(cx).state.read(cx).value().as_ref(),
            "echo one\n",
            "the editor does not hold the file"
        );
        assert_eq!(
            view.read(cx).state.read(cx).language_name().as_ref(),
            "bash",
            "the file is not highlighted as a shell script"
        );
    });

    // An edit in the editor waits for an explicit save.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
            let Some(view) = tab.panes().into_iter().find_map(|pane| match pane {
                Pane::Code(view) => Some(view),
                _ => None,
            }) else {
                panic!("the tab holds no code pane");
            };
            view.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    state.insert("echo two\n", window, cx);
                });
            });
        });
    })
    .expect("edit the file");
    cx.run_until_parked();
    cx.advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(&file).expect("the file"),
        "echo one\n",
        "the code editor saved without being asked"
    );

    // Ctrl+S writes the buffer.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-s").expect("ctrl-s"), cx);
    })
    .expect("save key");
    cx.run_until_parked();
    let saved = fs::read_to_string(&file).expect("the edited file");
    assert!(saved.contains("echo two"), "{saved:?}");

    // The prompt asks for the path, and Escape closes it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_file_prompt(window, cx);
        });
    })
    .expect("open the prompt");
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .file_prompt
            .is_some()),
        "the prompt did not open"
    );
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
    })
    .expect("escape");
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .file_prompt
            .is_none()),
        "escape did not close the prompt"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_path_with_a_line_opens_the_file_there() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "at-line", PROJECT_FILES);
    let file = dir.join("output.rs");
    fs::write(&file, "one\ntwo\nthree\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file_at(file.clone(), Some(3), Some(2), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();

    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        let Some(view) = tab.panes().into_iter().find_map(|pane| match pane {
            Pane::Code(view) => Some(view),
            _ => None,
        }) else {
            panic!("the tab holds no code pane");
        };
        let cursor = view.read(cx).state.read(cx).cursor_position();
        assert_eq!(
            (cursor.line, cursor.character),
            (2, 1),
            "the caret is not on the line the path named"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_markdown_file_opens_in_the_note_editor_and_switches_to_raw_source() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "markdown-file", PROJECT_FILES);
    let file = dir.join("note.md");
    fs::write(&file, "# Title\n\nbody\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();

    let markdown = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
            assert!(
                tab.is_markdown(),
                "the file did not open in the note editor"
            );
            assert_eq!(tab.title(cx).as_ref(), "note.md");
            tab.panes().into_iter().find_map(|pane| match pane {
                Pane::Markdown(view) => Some(view),
                _ => None,
            })
        })
        .expect("the tab holds no markdown pane");
    assert!(
        markdown
            .read_with(&cx, |view, cx| view.state.read(cx).source())
            .contains("# Title"),
        "the editor does not hold the file"
    );

    // The raw mode shows the same text, and going back reparses it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let index = workspace.active_tab_of(0, cx);
            workspace.toggle_markdown_raw(index, window, cx);
        });
    })
    .expect("switch to raw");
    assert!(markdown.read_with(&cx, |view, _| view.is_raw()));
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let index = workspace.active_tab_of(0, cx);
            workspace.toggle_markdown_raw(index, window, cx);
        });
    })
    .expect("switch back");
    assert!(!markdown.read_with(&cx, |view, _| view.is_raw()));
    assert!(
        markdown
            .read_with(&cx, |view, cx| view.state.read(cx).source())
            .contains("# Title"),
        "raw mode lost the file's text"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn markdown_auto_write_updates_the_file_when_nothing_changed() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "markdown-auto-write", PROJECT_FILES);
    let file = dir.join("note.md");
    fs::write(&file, "# Title\n\nbody\n").expect("the file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
            let view = tab.markdown_view().expect("a markdown tab");
            view.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    assert!(state.insert_line_at_start(cx));
                });
            });
        });
    })
    .expect("edit the markdown");
    cx.run_until_parked();
    cx.advance_clock(std::time::Duration::from_millis(320));
    cx.run_until_parked();
    let written = fs::read_to_string(&file).expect("the written file");
    assert!(
        written.contains("Title") && written.contains("body"),
        "the auto-write did not reach the file: {written:?}"
    );
    let markdown = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        entry.tabs[workspace.active_tab_of(0, cx)].markdown_view()
    });
    let markdown = markdown.expect("the markdown view");
    assert!(!markdown.read_with(&cx, |view, _| view.has_conflict()));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn markdown_auto_write_does_not_overwrite_an_external_change() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "markdown-conflict", PROJECT_FILES);
    let file = dir.join("note.md");
    fs::write(&file, "# Title\n\nbody\n").expect("the file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    let markdown = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            entry.tabs[workspace.active_tab_of(0, cx)].markdown_view()
        })
        .expect("the markdown view");

    // Another program writes the file while the editor has unsaved edits waiting.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |_workspace, cx| {
            markdown.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    assert!(state.insert_line_at_start(cx));
                });
            });
        });
    })
    .expect("edit the markdown");
    cx.run_until_parked();
    fs::write(&file, "# Outside change\n\nother\n").expect("external write");
    cx.advance_clock(std::time::Duration::from_millis(320));
    cx.run_until_parked();

    assert_eq!(
        fs::read_to_string(&file).expect("the file"),
        "# Outside change\n\nother\n",
        "the auto-write overwrote the external change"
    );
    assert!(
        markdown.read_with(&cx, |view, _| view.has_conflict()),
        "the conflict was not recorded"
    );
    assert!(
        markdown.read_with(&cx, |view, _| view
            .error()
            .is_some_and(|error| error.contains("changed on disk"))),
        "the conflict has no header warning"
    );
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(
            tab.has_conflict(cx),
            "the tab does not wear the conflict badge"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_large_file_is_opened_only_after_the_user_says_so() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code-large", PROJECT_FILES);
    let big = dir.join("big.log");
    // A file past the size the editor takes without asking.
    let bytes = crate::workspace::code::LARGE_FILE_BYTES + 1;
    fs::write(&big, vec![b'x'; bytes as usize]).expect("the big file");
    let small = dir.join("small.log");
    fs::write(&small, "echo one\n").expect("the small file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // A file the editor can take opens without asking.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(small.clone(), window, cx);
        });
    })
    .expect("open the small file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    workspace.read_with(&cx, |workspace, cx| {
        assert!(
            workspace.overlays.large_file.is_none(),
            "a small file was warned about"
        );
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        assert!(
            entry.tabs[workspace.active_tab_of(0, cx)].is_code(),
            "the small file did not open"
        );
    });

    // A file too big for the window asks first, and stays closed.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(big.clone(), window, cx);
        });
    })
    .expect("open the big file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, cx| {
        let large = workspace.overlays.large_file.as_ref().expect("the warning");
        assert_eq!(large.path, big, "the warning names another file");
        assert_eq!(large.bytes, bytes, "the warning miscounts the file");
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(
            !tab.is_code() || tab.title(cx).as_ref() != "big.log",
            "the big file opened without being asked for"
        );
    });

    // The warning is drawn over the window.
    let drawn = cx
        .update_window(handle, |_, window, _| {
            window
                .try_find(SharedString::from("large-file-open"))
                .is_some()
        })
        .expect("window");
    assert!(drawn, "the warning is not on the page");

    // Escape leaves the file closed.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
    })
    .expect("escape");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace.overlays.large_file.is_none(),
            "the warning stayed up"
        );
    });

    // The user says yes: the file opens.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(big.clone(), window, cx);
        });
    })
    .expect("open the big file again");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .large_file
            .is_some()),
        "the warning did not come up again"
    );
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::from("large-file-open"), cx);
    })
    .expect("open the file anyway");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, cx| {
        assert!(
            workspace.overlays.large_file.is_none(),
            "the warning stayed up"
        );
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "big.log");
    });

    // Enter opens the next big file too.
    let other = dir.join("other.log");
    fs::write(&other, vec![b'y'; bytes as usize]).expect("the other big file");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(other.clone(), window, cx);
        });
    })
    .expect("open the other big file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
    })
    .expect("enter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, cx| {
        assert!(
            workspace.overlays.large_file.is_none(),
            "the warning stayed up"
        );
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "other.log");
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_changed_on_disk_is_not_written_over() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code-changed", PROJECT_FILES);
    let file = dir.join("payload.sh");
    fs::write(&file, "echo one\n").expect("the file");

    let (mut cx, handle, workspace) = code_window(&dir, &file);

    // The file changes underneath: another program wrote it.
    fs::write(&file, "echo elsewhere\n").expect("the file");

    // The user types in the editor.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let entry = workspace
                .spaces
                .set
                .read(cx)
                .get(workspace.spaces.active.expect("a space"))
                .expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
            let view = tab.code_view().expect("a code tab");
            view.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    state.insert("echo two\n", window, cx);
                });
            });
        });
    })
    .expect("edit the file");
    cx.run_until_parked();
    cx.advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();

    // Typing does not write anything on its own.
    cx.advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    let saved = fs::read_to_string(&file).expect("the edited file");
    assert_eq!(saved, "echo elsewhere\n", "typing wrote the file");

    // An explicit save still refuses to overwrite the other change.
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-s").expect("ctrl-s"), cx);
    })
    .expect("save key");
    cx.run_until_parked();
    let saved = fs::read_to_string(&file).expect("the edited file");
    assert_eq!(
        saved, "echo elsewhere\n",
        "an explicit save wrote over the other change"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .code_conflict
            .is_some()),
        "the conflicting save did not warn the user"
    );
}

#[test]
fn ctrl_slash_toggles_comments_for_the_language() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code-comment", PROJECT_FILES);
    let rust_file = dir.join("payload.rs");
    fs::write(&rust_file, "fn main() {\n    let x = 1;\n}\n").expect("the file");
    let (mut cx, handle, workspace) = code_window(&dir, &rust_file);

    let press = |cx: &mut HeadlessAppContext, key: &'static str| {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).expect("keystroke"), cx);
        })
        .expect("key");
        cx.run_until_parked();
    };

    // The caret starts on line 1; Ctrl+/ comments the line.
    press(&mut cx, "ctrl-/");
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "// fn main() {\n    let x = 1;\n}\n"
    );
    // The same chord uncomments it.
    press(&mut cx, "ctrl-/");
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "fn main() {\n    let x = 1;\n}\n"
    );

    // A multi-line selection comments every non-empty line as one undo step.
    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        let view = tab.code_view().expect("a code tab");
        view.update(cx, |view, cx| {
            view.state.update(cx, |state, cx| {
                state.set_selected_range(0..state.text().len(), cx);
            });
        });
    });
    press(&mut cx, "ctrl-/");
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "// fn main() {\n    // let x = 1;\n// }\n"
    );
    press(&mut cx, "ctrl-z");
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "fn main() {\n    let x = 1;\n}\n",
        "the comment toggle was not one undo step"
    );

    // Python uses `#`, not `//`.
    let py_file = dir.join("payload.py");
    fs::write(&py_file, "print(1)\n").expect("the python file");
    let (mut cx, handle, workspace) = code_window(&dir, &py_file);
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-/").expect("keystroke"), cx);
    })
    .expect("key");
    cx.run_until_parked();
    assert_eq!(code_editor_text(&workspace, &cx), "# print(1)\n");

    // HTML uses `<!-- -->` around the line.
    let html_file = dir.join("payload.html");
    fs::write(&html_file, "<p>hi</p>\n").expect("the html file");
    let (mut cx, handle, workspace) = code_window(&dir, &html_file);
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-/").expect("keystroke"), cx);
    })
    .expect("key");
    cx.run_until_parked();
    assert_eq!(code_editor_text(&workspace, &cx), "<!-- <p>hi</p> -->\n");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_f_and_ctrl_h_open_find_and_replace_in_the_code_editor() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code-find", PROJECT_FILES);
    let file = dir.join("payload.rs");
    fs::write(&file, "let one = 1; let one = 2;\n").expect("the file");
    let (mut cx, handle, workspace) = code_window(&dir, &file);
    render_frames(&mut cx, handle, 5);

    let view = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        entry.tabs[workspace.active_tab_of(0, cx)]
            .code_view()
            .expect("a code tab")
    });
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            let focus = view.focus_handle(cx);
            focus.focus(window, cx);
        });
    })
    .expect("focus");
    render_frames(&mut cx, handle, 5);

    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-f").expect("chord"), cx);
    })
    .expect("ctrl-f");
    cx.run_until_parked();
    assert!(
        view.read_with(&cx, |view, cx| view.state.read(cx).search_session().open),
        "Ctrl+F did not open the code editor's find panel"
    );

    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-h").expect("chord"), cx);
    })
    .expect("ctrl-h");
    cx.run_until_parked();
    assert!(
        view.read_with(&cx, |view, cx| {
            let session = view.state.read(cx).search_session();
            session.open && session.replace_mode
        }),
        "Ctrl+H did not show the code editor's replace row"
    );

    // The panel searches and replaces through the editor's own engine.
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.state.update(cx, |state, cx| {
                state.set_search_query("one", true, cx);
                assert_eq!(state.replace_all_search_matches("two", window, cx), 2);
            });
        });
    })
    .expect("replace");
    cx.run_until_parked();
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "let two = 1; let two = 2;\n",
        "the code editor did not replace every match"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_changed_on_disk_is_read_again_when_its_tab_is_shown() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "code-reload", PROJECT_FILES);
    let file = dir.join("payload.sh");
    fs::write(&file, "echo one\n").expect("the file");

    let (mut cx, handle, workspace) = code_window(&dir, &file);
    assert_eq!(
        code_editor_text(&workspace, &cx),
        "echo one\n",
        "the editor does not hold the file"
    );

    // The file changes underneath, and the tab is shown again.
    fs::write(&file, "echo elsewhere\n").expect("the file");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.sync_code_files(window, cx);
        });
    })
    .expect("show the tab");
    cx.run_until_parked();

    assert_eq!(
        code_editor_text(&workspace, &cx),
        "echo elsewhere\n",
        "the editor did not pick up the file"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_an_edited_untitled_tab_asks_before_discarding() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = temp_project("voidterm-window", "untitled-discard", PROJECT_FILES);
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    let base_tabs = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .len()
    });

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_untitled_code_tab(Some(dir.clone()), window, cx);
        });
    })
    .expect("new untitled tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // An untouched untitled tab closes without a prompt.
    let untouched = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.active_tab_of(space, cx)
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.close_tab(untouched, window, cx)
        });
    })
    .expect("close untouched tab");
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .confirm_discard
            .is_none()),
        "an untouched untitled tab asked to discard"
    );

    // An edited untitled tab asks; Discard closes it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_untitled_code_tab(Some(dir.clone()), window, cx);
        });
    })
    .expect("new untitled tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let (view, tab) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let tab = workspace.active_tab_of(space, cx);
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let view = entry.tabs[tab].code_view().expect("the code view");
        (view, tab)
    });
    crate::test_support::type_keys(&mut cx, handle, &["h", "i"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(view.read_with(&cx, |view, _| view.is_dirty()));
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_tab(tab, window, cx));
    })
    .expect("close edited tab");
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .overlays
            .confirm_discard
            .is_some()),
        "an edited untitled tab closed without asking"
    );
    let still_open = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .len()
    });
    assert_eq!(
        still_open,
        base_tabs + 1,
        "the tab closed before the prompt was answered"
    );
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.confirm_discard_close(window, cx)
        });
    })
    .expect("confirm discard");
    let tabs_after = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .len()
    });
    assert_eq!(
        tabs_after, base_tabs,
        "Discard did not close the untitled tab"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reopening_an_open_markdown_file_focuses_its_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "markdown-reopen", PROJECT_FILES);
    let file = dir.join("note.md");
    fs::write(&file, "# Title\n\nbody\n").expect("the file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    let (tab_index, count) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        (workspace.active_tab_of(0, cx), entry.tabs.len())
    });

    // Leave the file's tab for a new terminal tab, then open the same file again.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    })
    .expect("new tab");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("reopen the file");
    cx.run_until_parked();

    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        assert_eq!(
            entry.tabs.len(),
            count + 1,
            "reopening the file opened a second tab for it"
        );
        assert_eq!(
            workspace.active_tab_of(0, cx),
            tab_index,
            "reopening the file did not bring its tab back"
        );
        assert!(entry.tabs[tab_index].is_markdown());
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_clean_file_reloads_from_disk_without_changing_tabs() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "reload-clean", PROJECT_FILES);
    let code = dir.join("payload.sh");
    let markdown = dir.join("note.md");
    fs::write(&code, "echo one\n").expect("the code file");
    fs::write(&markdown, "# One\n\nbody\n").expect("the markdown file");
    let (mut cx, handle, workspace) = code_window(&dir, &code);
    let code_view = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[workspace.active_tab_of(0, cx)]
            .code_view()
            .expect("a code view")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let code_tab = workspace.active_tab_of(0, cx);
            workspace.pin_tab(code_tab, cx);
            workspace.open_code_file(markdown.clone(), window, cx);
        });
    })
    .expect("open the markdown file");
    cx.run_until_parked();
    let markdown_view = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[workspace.active_tab_of(0, cx)]
            .markdown_view()
            .expect("a markdown view")
    });

    // Both files change on disk while the window is watching; neither tab is edited.
    fs::write(&code, "echo two\n").expect("changed code file");
    fs::write(&markdown, "# Two\n\nchanged\n").expect("changed markdown file");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sync_code_disk_conflicts(cx);
    });
    cx.run_until_parked();

    assert_eq!(
        code_view.read_with(&cx, |view, cx| view.text(cx)),
        "echo two\n",
        "the clean code file did not reload"
    );
    assert!(
        markdown_view
            .read_with(&cx, |view, cx| view.state.read(cx).source())
            .contains("# Two"),
        "the clean markdown file did not reload"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .markdown_conflict
            .is_none()),
        "a clean reload raised a conflict warning"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_markdown_conflict_warns_and_overwrites_when_confirmed() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project(
        "voidterm-window",
        "markdown-conflict-warning",
        PROJECT_FILES,
    );
    let file = dir.join("note.md");
    fs::write(&file, "# Title\n\nbody\n").expect("the file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    let markdown = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[workspace.active_tab_of(0, cx)]
            .markdown_view()
            .expect("the markdown view")
    });

    // Edit locally, then another program writes the same file before the write lands.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |_workspace, cx| {
            markdown.update(cx, |view, cx| {
                view.state.update(cx, |state, cx| {
                    assert!(state.insert_line_at_start(cx));
                });
            });
        });
    })
    .expect("edit the markdown");
    cx.run_until_parked();
    fs::write(&file, "# Outside change\n\nother\n").expect("external write");
    cx.advance_clock(std::time::Duration::from_millis(320));
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace
            .overlays
            .markdown_conflict
            .as_ref()
            .is_some_and(|view| view == &markdown)),
        "a conflicting Markdown save did not warn"
    );

    // Confirming Overwrite writes the local edits over the external version.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.overlays.markdown_conflict = None;
            markdown.update(cx, |view, cx| view.overwrite_conflict(cx));
        });
    })
    .expect("overwrite the conflict");
    cx.run_until_parked();
    let written = fs::read_to_string(&file).expect("the file");
    assert!(
        written.contains("# Title") && !written.contains("Outside change"),
        "Overwrite did not replace the external change: {written:?}"
    );
    assert!(
        !markdown.read_with(&cx, |view, _| view.has_conflict()),
        "the conflict stayed set after Overwrite"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shift_selected_tabs_close_together() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tab-multi-close", PROJECT_FILES);
    let first = dir.join("first.md");
    let second = dir.join("second.md");
    fs::write(&first, "one\n").expect("first file");
    fs::write(&second, "two\n").expect("second file");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Pin the first file so the second opens in a tab of its own.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(first.clone(), window, cx);
        });
    })
    .expect("open the first file");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let index = workspace.active_tab_of(0, cx);
            workspace.pin_tab(index, cx);
            workspace.open_code_file(second.clone(), window, cx);
        });
    })
    .expect("open the second file");
    cx.run_until_parked();

    let (tab1, tab2, before) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tabs: Vec<usize> = entry
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.is_markdown())
            .map(|(index, _)| index)
            .collect();
        (tabs[0], tabs[1], entry.tabs.len())
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.select_tab(tab1, window, cx);
            workspace.shift_tab_click(tab2, window, cx);
        });
    })
    .expect("select the range");
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.selected_tabs(cx)),
        vec![tab1, tab2],
        "Shift-clicking did not select both file tabs"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_tab(tab2, window, cx));
    })
    .expect("close selected tabs");
    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(
            workspace.tabs_in(0, cx),
            before - 2,
            "closing the selection did not close both tabs"
        );
        assert!(workspace.selected_tabs(cx).is_empty());
        assert!(
            workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0].is_document(),
            "the permanent document tab was closed"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn quitting_with_an_edited_untitled_tab_asks_first() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = temp_project("voidterm-window", "quit-unsaved", PROJECT_FILES);
    let mut cx = headless_context();
    cx.update(crate::workspace::bind_keys);
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_untitled_code_tab(Some(dir.clone()), window, cx);
        });
    })
    .expect("new untitled tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    crate::test_support::type_keys(&mut cx, handle, &["h", "i"]);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.request_quit(window, cx));
    })
    .expect("request quit");
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.overlays.confirm_quit,
            "quitting with unsaved edits did not ask"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}
