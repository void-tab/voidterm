//! Inserting terminal selections, last commands, and copied output into notes.

use super::helpers::PROJECT_FILES;
use super::*;

#[test]
fn inserting_a_terminal_selection_writes_the_note_and_ansi_snippet() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project(
        "voidterm-interactions",
        "insert-selection",
        PROJECT_FILES,
    );
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Focus the terminal tab and run a coloured command through the real PTY.
    let terminal = workspace.update(&mut cx, |workspace, cx| {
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
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs[index]
            .terminals()
            .into_iter()
            .next()
            .expect("a terminal")
    });
    crate::test_support::render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus the terminal");
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "printf '\\033[31mred\\033[0m hello\\n'".to_owned(),
        ));
    });
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |terminal, cx| terminal.paste(window, cx));
    })
    .expect("paste into the shell");
    crate::test_support::type_keys(&mut cx, handle, &["enter"]);

    // Pump until the coloured line is on screen, then select the whole screen.
    let mut snippet = None;
    for _ in 0..200 {
        crate::test_support::render_frames(&mut cx, handle, 1);
        snippet = cx.update_entity(&terminal, |terminal, cx| {
            terminal.select_all(cx);
            terminal.selection_snippet()
        });
        if snippet
            .as_ref()
            .is_some_and(|snippet| snippet.plain.contains("red hello"))
        {
            break;
        }
    }
    let snippet = snippet.expect("the shell printed the command");
    assert!(snippet.plain.contains("red hello"), "{:?}", snippet.plain);

    // Insert it the way the menu and Ctrl+Shift+E do.
    cx.update_window(handle, |_, window, cx| {
        let snippet = snippet.clone();
        workspace.update(cx, |workspace, cx| {
            workspace.insert_terminal_snippet(snippet, window, cx);
        });
    })
    .expect("insert");
    crate::test_support::render_frames(&mut cx, handle, 5);

    let note = fs::read_to_string(dir.join("enumeration.md")).expect("note");
    let snippets = dir.join(".voidterm/snippets");
    let id = fs::read_dir(&snippets)
        .expect("snippet directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| !name.starts_with('.'))
        .expect("a snippet file");
    let ansi = fs::read(snippets.join(&id)).expect("snippet bytes");
    let parsed = markdown_editor::parse_ansi(&ansi);
    assert!(parsed.text.contains("red hello"), "{:?}", parsed.text);

    let fence = format!("```sh id={id}\n");
    let start = note
        .find(&fence)
        .map(|start| start + fence.len())
        .unwrap_or_else(|| panic!("no snippet fence in the note:\n{note}"));
    let end = note[start..]
        .find("\n```")
        .map(|end| start + end)
        .expect("closing fence");
    assert_eq!(
        &note[start..end],
        parsed.text,
        "the plain block and the ANSI snippet must render the same text"
    );
    assert!(
        parsed
            .runs
            .iter()
            .any(|run| run.style.fg != markdown_editor::AnsiColor::Default),
        "the capture lost its colour: {:?}",
        parsed.runs
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_shift_e_inserts_the_last_command_when_nothing_is_selected() {
    use std::os::unix::fs::PermissionsExt as _;

    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project(
        "voidterm-interactions",
        "insert-last-command",
        PROJECT_FILES,
    );
    let script = dir.join("fake-shell.sh");
    fs::write(
        &script,
        "#!/bin/sh\n\
         n=\"$VOIDTERM_MARKER_NONCE\"\n\
         printf '\\033]133;A;vtn=%s\\007\\033]133;C;cmdline=echo hi;vtn=%s\\007\\033[31mhi\\033[0m\\r\\n\\033]133;D;0;vtn=%s\\007' \"$n\" \"$n\" \"$n\"\n\
         while IFS= read -r line; do :; done\n",
    )
    .expect("fake shell");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = crate::test_support::headless_context();
    cx.update(super::bind_keys);
    let (handle, workspace) = crate::test_support::open_workspace_window(
        &mut cx,
        &dir,
        script.to_str().expect("a UTF-8 shell path"),
        crate::test_support::WorkspaceKind::Project,
        crate::test_support::TEST_WINDOW_SIZE,
    );
    cx.run_until_parked();

    // Focus the terminal tab, leaving nothing selected.
    let terminal = workspace.update(&mut cx, |workspace, cx| {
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
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs[index]
            .terminals()
            .into_iter()
            .next()
            .expect("a terminal")
    });
    crate::test_support::render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus the terminal");

    let mut captured = false;
    for _ in 0..200 {
        crate::test_support::render_frames(&mut cx, handle, 1);
        captured = cx.update_entity(&terminal, |terminal, _| {
            terminal
                .last_command_block()
                .is_some_and(|block| block.command == "echo hi" && block.plain.contains("hi"))
        });
        if captured {
            break;
        }
    }
    assert!(captured, "the fake shell's command did not finish");
    assert!(
        !terminal.read_with(&cx, |terminal, _| terminal.has_selection()),
        "the terminal unexpectedly has a selection"
    );

    crate::test_support::type_keys(&mut cx, handle, &["ctrl-shift-e"]);
    crate::test_support::render_frames(&mut cx, handle, 10);

    let note = fs::read_to_string(dir.join("enumeration.md")).expect("note");
    assert!(
        note.contains("$ echo hi\nhi"),
        "the note does not hold the last command and output:\n{note}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Copying terminal output and pasting it into a note gives the note an
/// ANSI code block: the capture goes to the project's snippets, and the
/// fence names it.
#[test]
fn copying_terminal_output_pastes_an_ansi_code_block() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "copy-paste", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Focus the terminal tab and run a coloured command through the real PTY.
    let terminal = workspace.update(&mut cx, |workspace, cx| {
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
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs[index]
            .terminals()
            .into_iter()
            .next()
            .expect("a terminal")
    });
    crate::test_support::render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus the terminal");
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "printf '\\033[31mred\\033[0m hello\\n'".to_owned(),
        ));
    });
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |terminal, cx| terminal.paste(window, cx));
    })
    .expect("paste into the shell");
    crate::test_support::type_keys(&mut cx, handle, &["enter"]);

    // Pump until the coloured line is on screen, then select it and copy it.
    let mut copied = false;
    for _ in 0..200 {
        crate::test_support::render_frames(&mut cx, handle, 1);
        copied = cx.update_entity(&terminal, |terminal, cx| {
            terminal.select_all(cx);
            let Some(snippet) = terminal.selection_snippet() else {
                return false;
            };
            if !snippet.plain.contains("red hello") {
                return false;
            }
            terminal.copy_selection(cx);
            true
        });
        if copied {
            break;
        }
    }
    assert!(copied, "the shell printed the command");

    // The clipboard holds the text, and the capture it was printed with.
    let (text, metadata) = cx.update(|cx| {
        let item = cx.read_from_clipboard().expect("the clipboard");
        (item.text(), item.metadata().cloned())
    });
    assert!(
        text.as_deref()
            .is_some_and(|text| text.contains("red hello")),
        "{text:?}"
    );
    let metadata = metadata.expect("the copy carries the capture");
    assert!(
        metadata.starts_with("gpui-kit/block-editor/capture/v1"),
        "{metadata:?}"
    );

    // Paste it into the note.
    let space = workspace.read_with(&cx, |workspace, _| {
        workspace.spaces.active.expect("a space")
    });
    let editor = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace
                    .ensure_document(space, window, cx)
                    .expect("a document editor")
                    .0
            })
        })
        .expect("the note");
    editor.update(&mut cx, |editor, cx| {
        editor.select_end(cx).expect("the end of the note");
        editor.paste_clipboard(false, cx);
    });
    cx.run_until_parked();

    // The capture was written to the project's snippets.
    let snippets = dir.join(".voidterm/snippets");
    let id = fs::read_dir(&snippets)
        .expect("snippet directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| !name.starts_with('.'))
        .expect("a snippet file");
    let ansi = fs::read(snippets.join(&id)).expect("snippet bytes");
    let parsed = markdown_editor::parse_ansi(&ansi);
    assert!(parsed.text.contains("red hello"), "{:?}", parsed.text);
    assert!(
        parsed
            .runs
            .iter()
            .any(|run| run.style.fg != markdown_editor::AnsiColor::Default),
        "the capture lost its colour: {:?}",
        parsed.runs
    );

    // The note holds a code block that names the snippet.
    let note = fs::read_to_string(dir.join("enumeration.md")).expect("note");
    assert!(
        note.contains(&format!("```sh id={id}\n")),
        "the fence does not name the snippet:\n{note}"
    );
    assert!(
        note.contains("red hello"),
        "the note does not hold the output:\n{note}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn inserting_a_command_block_writes_its_command_and_coloured_output() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "insert-command", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    let block = crate::terminal_view::CommandBlock {
        command: "echo hi".to_owned(),
        exit_code: Some(0),
        output: b"\x1b[31mhi\x1b[0m\r\n".to_vec(),
        plain: "hi\n".to_owned(),
        duration: Some(std::time::Duration::from_millis(12)),
        truncated: false,
    };
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.insert_command_block(block, window, cx);
        });
    })
    .expect("insert command");
    crate::test_support::render_frames(&mut cx, handle, 10);

    let note = fs::read_to_string(dir.join("enumeration.md")).expect("note");
    assert!(
        note.contains("$ echo hi\nhi"),
        "the note does not hold the command and output:\n{note}"
    );
    let snippet = fs::read_dir(dir.join(".voidterm/snippets"))
        .expect("snippet directory")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.is_file())
        .expect("a snippet file");
    let ansi = fs::read(&snippet).expect("snippet bytes");
    let parsed = markdown_editor::parse_ansi(&ansi);
    assert!(parsed.text.contains("echo hi"));
    assert!(parsed.text.contains("hi"));
    assert!(
        parsed
            .runs
            .iter()
            .any(|run| run.style.fg != markdown_editor::AnsiColor::Default),
        "the command block lost its colour: {:?}",
        parsed.runs
    );
    assert!(
        note.contains("id="),
        "the fence does not name its snippet:\n{note}"
    );

    let _ = fs::remove_dir_all(&dir);
}
