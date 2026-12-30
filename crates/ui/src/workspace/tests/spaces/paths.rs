//! Path-space merging and how terminal-mode path spaces join a project.

use super::*;

#[test]
fn path_spaces_merge_into_a_path_or_note_and_notes_never_merge_into_notes() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "merge-spaces", PROJECT_FILES);
    let kept = dir.join("kept");
    fs::create_dir_all(&kept).expect("path space root");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    let (first_path, second_path) = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let mut make_path = |cx: &mut Context<Workspace>| {
                    let index = workspace.spaces.set.update(cx, |spaces, _| {
                        spaces.push(SpaceEntry::path(kept.clone(), "kept".to_owned()));
                        spaces.len() - 1
                    });
                    workspace.activate(index, window, cx);
                    index
                };
                (make_path(cx), make_path(cx))
            })
        })
        .expect("create two path spaces");
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len()),
        4,
        "two notes and two path spaces"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.merge_space(second_path, first_path, window, cx);
        });
    })
    .expect("merge the duplicate path space");

    let (len, tabs, saved_paths) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.spaces.set.read(cx).len(),
            workspace
                .spaces
                .set
                .read(cx)
                .get(first_path)
                .map(|entry| entry.tabs.len())
                .unwrap_or_default(),
            workspace
                .project
                .as_ref()
                .map(|project| project.path_spaces().len())
                .unwrap_or_default(),
        )
    });
    assert_eq!(len, 3, "merging a path space left the source row behind");
    assert_eq!(
        tabs, 2,
        "the target path space did not receive the source tabs"
    );
    assert_eq!(
        saved_paths, 1,
        "the merged path space stayed in the metadata"
    );

    // A path space can merge into a note space.
    let third_path = cx
        .update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let index = workspace.spaces.set.update(cx, |spaces, _| {
                    spaces.push(SpaceEntry::path(kept.clone(), "kept".to_owned()));
                    spaces.len() - 1
                });
                workspace.activate(index, window, cx);
                index
            })
        })
        .expect("create a third path space");
    let note_index = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(SpaceEntry::is_topical)
            .expect("a note space")
    });
    let note_tabs_before = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(note_index)
            .map(|entry| entry.tabs.len())
            .unwrap_or_default()
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.merge_space(third_path, note_index, window, cx);
        });
    })
    .expect("merge a path space into the note");

    let (len, note_tabs_after) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.spaces.set.read(cx).len(),
            workspace
                .spaces
                .set
                .read(cx)
                .get(note_index)
                .map(|entry| entry.tabs.len())
                .unwrap_or_default(),
        )
    });
    assert_eq!(
        len, 3,
        "the merged path space row stayed behind or a space went missing"
    );
    assert_eq!(
        note_tabs_after,
        note_tabs_before + 1,
        "the note did not receive the path space's tab"
    );

    // A note space is never a merge source: two notes cannot be merged.
    let len_before = workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len());
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.merge_space(0, 1, window, cx);
            workspace.merge_space(1, 0, window, cx);
        });
    })
    .expect("attempt note merges");
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len()),
        len_before,
        "a note space merged into another note space"
    );
    workspace.update(&mut cx, |workspace, cx| {
        workspace.open_space_menu(note_index, point(px(20.0), px(20.0)), cx);
    });
    let labels = workspace.read_with(&cx, |workspace, _cx| menu_labels(workspace));
    assert!(
        !labels.iter().any(|label| label.contains("Merge")),
        "the note menu offered a merge: {labels:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn terminal_mode_path_spaces_in_a_project_are_dashed_and_move_into_the_project() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "dashed-terminal-spaces", PROJECT_FILES);
    let inside = dir.join("inside");
    fs::create_dir_all(&inside).expect("inside directory");
    let outside = temp_dir("voidterm-window", "dashed-terminal-outside");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update(|cx| {
        let terminal = crate::workspace::space_set::TerminalSpaces::get(cx);
        terminal.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::path(inside.clone(), "inside".to_owned()));
            spaces.push(SpaceEntry::path(outside.clone(), "outside".to_owned()));
        });
    });
    workspace.update(&mut cx, |workspace, cx| {
        workspace.watch_terminal_spaces(cx);
    });
    render_frames(&mut cx, handle, 10);
    let rows = workspace.read_with(&cx, |workspace, cx| workspace.terminal_space_rows(cx));
    assert_eq!(
        rows.len(),
        1,
        "expected only the in-project terminal space: {}",
        rows.len()
    );
    assert_eq!(rows[0].mark, SpaceMark::PathDashed);
    assert_eq!(rows[0].name, "inside");
    let terminal_index = rows[0].index;
    let terminal_id = workspace.read_with(&cx, |_workspace, cx| {
        crate::workspace::space_set::TerminalSpaces::peek(cx)
            .and_then(|spaces| spaces.read(cx).get(terminal_index).map(|entry| entry.id))
            .expect("the terminal space")
    });

    // Clicking the dashed row shows the terminal space inside the project without
    // switching to terminal mode.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.view_terminal_space(terminal_index, window, cx);
        });
    })
    .expect("view the dashed space in project mode");
    let (still_project, active_id) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.project.is_some(),
            workspace.active_space_entry(cx).map(|entry| entry.id),
        )
    });
    assert!(still_project, "viewing a dashed space left project mode");
    assert_eq!(active_id, Some(terminal_id));
    render_frames(&mut cx, handle, 6);

    // Selecting a project row returns to the project's own spaces.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.activate_project_space(0, window, cx);
        });
    })
    .expect("return to a project space");
    let (borrowed, active_is_project) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.spaces.borrowed.is_some(),
            workspace
                .active_space_entry(cx)
                .is_some_and(crate::workspace::SpaceEntry::is_topical),
        )
    });
    assert!(
        !borrowed,
        "the borrowed view stayed after selecting a project row"
    );
    assert!(
        active_is_project,
        "selecting a project row did not return to it"
    );

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.import_terminal_space(terminal_index, window, cx);
        });
    })
    .expect("import the terminal space");

    let (terminal_len, project_rows, saved) = workspace.read_with(&cx, |workspace, cx| {
        (
            crate::workspace::space_set::TerminalSpaces::peek(cx)
                .map(|spaces| spaces.read(cx).len())
                .unwrap_or_default(),
            workspace.space_rows(cx),
            workspace
                .project
                .as_ref()
                .map(|project| project.path_spaces().to_vec())
                .unwrap_or_default(),
        )
    });
    assert_eq!(
        terminal_len, 1,
        "the imported space stayed in terminal mode"
    );
    assert!(
        project_rows
            .iter()
            .any(|row| row.name == "inside" && row.mark == SpaceMark::Path),
        "the imported space is not a project path space: {:?}",
        project_rows
            .iter()
            .map(|row| (&row.name, row.mark))
            .collect::<Vec<_>>()
    );
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].root, inside);

    // A second terminal-mode space in the project can be closed from project mode.
    cx.update(|cx| {
        let terminal = crate::workspace::space_set::TerminalSpaces::get(cx);
        terminal.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::path(inside.clone(), "inside".to_owned()));
        });
    });
    let rows = workspace.read_with(&cx, |workspace, cx| workspace.terminal_space_rows(cx));
    assert_eq!(rows.len(), 1);
    let close_index = rows[0].index;
    workspace.update(&mut cx, |workspace, cx| {
        workspace.close_terminal_space(close_index, cx);
    });
    let terminal_len = workspace.read_with(&cx, |_workspace, cx| {
        crate::workspace::space_set::TerminalSpaces::peek(cx)
            .map(|spaces| spaces.read(cx).len())
            .unwrap_or_default()
    });
    assert_eq!(
        terminal_len, 1,
        "the closed terminal space stayed in terminal mode"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}
