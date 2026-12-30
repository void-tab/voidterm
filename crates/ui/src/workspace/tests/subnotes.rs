//! Subnotes owned by a note space: listed in its menu, opened by wiki links,
//! and carried along when the master note is renamed.

use super::*;

const SUBNOTE_FILES: &[(&str, &str)] = &[
    ("research.md", "# Research\n\nA short note.\n"),
    ("timeline.md", "# Timeline\n\nNo entries yet.\n"),
    ("research/plan.md", "# Plan\n\nSteps.\n\n```qs\n\n```\n"),
    ("voidterm.toml", "[project]\n"),
];

#[test]
fn subnotes_open_from_the_space_menu_and_wiki_links() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }
    let dir = temp_project("voidterm-window", "subnotes-menu", SUBNOTE_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let (index, subnotes) = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.name() == "Research")
            .expect("the Research space");
        let notes: Vec<String> = workspace
            .spaces
            .set
            .read(cx)
            .get(index)
            .expect("the space")
            .subnotes
            .iter()
            .map(|note| note.name.clone())
            .collect();
        (index, notes)
    });
    assert_eq!(
        subnotes,
        ["Plan"],
        "the subnote was not read from its folder"
    );

    // The space menu lists the subnote between Notes and Delete.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_space_menu(index, point(px(20.0), px(100.0)), cx);
        });
    })
    .expect("open the space menu");
    let (labels, commands, separators) = workspace.read_with(&cx, |workspace, _| {
        let menu = workspace.overlays.menu.as_ref().expect("the space menu");
        (
            menu.items
                .iter()
                .map(|item| item.label.to_string())
                .collect::<Vec<_>>(),
            menu.items
                .iter()
                .map(|item| item.command.as_str().to_owned())
                .collect::<Vec<_>>(),
            menu.items
                .iter()
                .map(|item| item.separator_before)
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(labels, ["Rename", "Notes", "Plan", "Delete"]);
    assert_eq!(commands[2], "core.space.open-subnote");
    assert_eq!(separators, [false, false, true, true]);

    // Picking it opens a note tab for that file.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(2, window, cx));
    })
    .expect("pick the subnote");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    let (title, is_note, path) = workspace.read_with(&cx, |workspace, cx| {
        let active = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(active).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(active, cx)];
        let view = tab.markdown_view().expect("the subnote tab");
        (
            view.read(cx).name().to_string(),
            view.read(cx).is_note(),
            view.read(cx).path.clone(),
        )
    });
    assert_eq!(title, "Plan");
    assert!(is_note, "the subnote tab is not marked as a note");
    assert_eq!(path, dir.join("research/plan.md"));
    // A quickshell fence in the subnote gets its live shell, scoped to the file.
    let space = workspace.read_with(&cx, |workspace, _| {
        workspace.spaces.active.expect("a space")
    });
    let block = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(space, cx)];
        let view = tab.markdown_view().expect("the subnote tab");
        view.read(cx)
            .state
            .read(cx)
            .quickshell_blocks()
            .into_iter()
            .next()
            .expect("the quickshell block")
    });
    assert!(
        workspace
            .read_with(&cx, |workspace, cx| workspace
                .quickshell_of_markdown(space, &path, block, cx))
            .is_some(),
        "the subnote's quickshell fence did not get a shell"
    );

    // A wiki link to the subnote opens the same tab, not a second one.
    let tabs_before = workspace.read_with(&cx, |workspace, cx| {
        let active = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(active)
            .expect("a space")
            .tabs
            .len()
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_wiki_link("Plan", window, cx);
        });
    })
    .expect("follow the wiki link");
    cx.run_until_parked();
    let tabs_after = workspace.read_with(&cx, |workspace, cx| {
        let active = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(active)
            .expect("a space")
            .tabs
            .len()
    });
    assert_eq!(tabs_after, tabs_before, "the link opened a duplicate tab");

    // A missing link target becomes a new subnote of the same note space.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_wiki_link("Next Steps", window, cx);
        });
    })
    .expect("follow the missing link");
    cx.run_until_parked();
    let next = dir.join("research/next-steps.md");
    assert!(next.is_file(), "the missing link did not write its subnote");
    let (has_next, open_title) = workspace.read_with(&cx, |workspace, cx| {
        let active = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(active).expect("a space");
        let has_next = entry.subnotes.iter().any(|note| note.slug == "next-steps");
        let tab = &entry.tabs[workspace.active_tab_of(active, cx)];
        let open_title = tab
            .markdown_view()
            .map(|view| view.read(cx).name().to_string());
        (has_next, open_title)
    });
    assert!(has_next, "the subnote was not added to the space");
    assert_eq!(open_title.as_deref(), Some("Next Steps"));

    // Renaming the master note moves its subnote folder and relocates open views.
    let plan_view = workspace
        .read_with(&cx, |workspace, cx| {
            let active = workspace.spaces.active.expect("a space");
            let entry = workspace.spaces.set.read(cx).get(active).expect("a space");
            entry.tabs.iter().find_map(|tab| {
                tab.markdown_view()
                    .filter(|view| view.read(cx).path == dir.join("research/plan.md"))
            })
        })
        .expect("the open Plan view");
    workspace.update(&mut cx, |workspace, cx| {
        workspace.commit_title(index, "Science", cx);
    });
    assert!(
        dir.join("science/plan.md").is_file(),
        "the folder did not move"
    );
    assert!(!dir.join("research").exists(), "the old folder stayed");
    let (note_path, view_path) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(index).expect("the space");
        let note_path = entry
            .subnotes
            .iter()
            .find(|note| note.slug == "plan")
            .map(|note| note.path.clone());
        (note_path, plan_view.read(cx).path.clone())
    });
    assert_eq!(note_path, Some(dir.join("science/plan.md")));
    assert_eq!(view_path, dir.join("science/plan.md"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_subnote_is_deleted_from_its_tab_menu_after_confirmation() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }
    let dir = temp_project("voidterm-window", "subnotes-delete", SUBNOTE_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    let index = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.name() == "Research")
            .expect("the Research space")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_subnote(index, "plan", window, cx);
        });
    })
    .expect("open the subnote");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    let (tab_index, tab_before, path, block) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(index).expect("the space");
        let tab_index = workspace.active_tab_of(index, cx);
        let view = entry.tabs[tab_index]
            .markdown_view()
            .expect("the subnote tab");
        let block = view
            .read(cx)
            .state
            .read(cx)
            .quickshell_blocks()
            .into_iter()
            .next()
            .expect("the quickshell block");
        (
            tab_index,
            entry.tabs.len(),
            view.read(cx).path.clone(),
            block,
        )
    });
    assert!(
        workspace
            .read_with(&cx, |workspace, cx| workspace
                .quickshell_of_markdown(index, &path, block, cx))
            .is_some(),
        "the subnote has no live quickshell before deletion"
    );

    // Right-clicking the subnote tab offers Delete note at the end.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tab_menu(tab_index, point(px(200.0), px(20.0)), cx);
        });
    })
    .expect("open the subnote tab menu");
    let (last_label, last_command, last_separator, count) =
        workspace.read_with(&cx, |workspace, _| {
            let menu = workspace.overlays.menu.as_ref().expect("the tab menu");
            let last = menu.items.last().expect("a menu item");
            (
                last.label.to_string(),
                last.command.as_str().to_owned(),
                last.separator_before,
                menu.items.len(),
            )
        });
    assert_eq!(last_label, "Delete note");
    assert_eq!(last_command, "core.tab.delete-subnote");
    assert!(last_separator, "Delete note is not set apart");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.run_menu(count - 1, window, cx)
        });
    })
    .expect("pick Delete note");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    workspace.read_with(&cx, |workspace, _| {
        let pending = workspace
            .overlays
            .confirm_subnote_delete
            .as_ref()
            .expect("the delete confirmation");
        assert_eq!(pending.space, index);
        assert_eq!(pending.slug, "plan");
    });
    assert!(
        path.is_file(),
        "Delete note removed the file before confirm"
    );

    // Confirm: the file moves to .voidterm/trash, the subnote and tab go.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_subnote(index, "plan", window, cx);
        });
    })
    .expect("confirm deletion");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(!path.exists(), "the subnote file stayed on disk");
    assert!(
        fs::read_dir(dir.join(".voidterm/trash"))
            .expect("the trash directory")
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().starts_with("plan-")),
        "the subnote file did not move to the trash"
    );
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(index).expect("the space");
        assert!(
            entry.subnotes.iter().all(|note| note.slug != "plan"),
            "the deleted subnote stayed in the space"
        );
        assert_eq!(
            entry.tabs.len(),
            tab_before - 1,
            "the deleted subnote tab stayed open"
        );
        assert!(
            workspace
                .quickshell_of_markdown(index, &path, block, cx)
                .is_none(),
            "the deleted subnote kept its quickshell"
        );
        assert!(workspace.overlays.confirm_subnote_delete.is_none());
    });

    let _ = fs::remove_dir_all(&dir);
}
