//! Tree row menu: create, rename, delete, cut, copy, paste, and copy path.

use super::*;

#[test]
fn the_file_tree_row_menu_creates_renames_and_deletes_entries() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-row-menu", PROJECT_FILES);
    let crates = dir.join("crates");
    fs::create_dir_all(&crates).expect("the crates dir");
    fs::write(crates.join("code.rs"), "fn main() {}\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();

    // Right-clicking a directory row offers New, Cut, Copy, Copy path, Rename and Delete.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    workspace.read_with(&cx, |workspace, _cx| {
        let menu = workspace.overlays.menu.as_ref().expect("the row menu");
        let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_ref()).collect();
        assert_eq!(
            labels,
            [
                "New file",
                "New folder",
                "Cut",
                "Copy",
                "Copy path",
                "Copy relative path",
                "Duplicate",
                "Open terminal here",
                "Reveal in file manager",
                "Rename",
                "Delete"
            ]
        );
    });

    // New file: an untitled code tab opens in that directory; Save As writes it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(0, window, cx));
    })
    .expect("pick New file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    assert!(
        !crates.join("new.rs").exists(),
        "New file wrote a file before Save"
    );
    let untitled = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(space, cx)];
        tab.code_view().expect("the untitled code view")
    });
    workspace.read_with(&cx, |_workspace, cx| {
        let view = untitled.read(cx);
        assert!(view.is_untitled(), "the new tab is not untitled");
        assert_eq!(view.name(), "Untitled");
        assert_eq!(view.save_dir(), crates.as_path());
    });
    cx.update_window(handle, |_, _window, cx| {
        untitled.update(cx, |view, cx| view.save(cx));
    })
    .expect("request save");
    render_frames(&mut cx, handle, 2);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let prompt = workspace
                .overlays
                .code_save
                .as_ref()
                .expect("the save prompt");
            let input = prompt.input.clone();
            input.update(cx, |input, cx| input.set_value("new.rs", window, cx));
            workspace.submit_code_save(window, cx);
        });
    })
    .expect("submit save as");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    assert!(crates.join("new.rs").is_file(), "new.rs was not saved");
    workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(space, cx)];
        let view = tab.code_view().expect("the saved code view");
        assert_eq!(view.read(cx).path, Some(crates.join("new.rs")));
    });

    // New folder.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(1, window, cx));
    })
    .expect("pick New folder");
    cx.run_until_parked();
    submit_tree_name(&mut cx, handle, &workspace, "src");
    assert!(crates.join("src").is_dir(), "src was not created");

    // Rename new.rs to main.rs.
    let file = crates.join("new.rs");
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&file, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(9, window, cx));
    })
    .expect("pick Rename");
    cx.run_until_parked();
    submit_tree_name(&mut cx, handle, &workspace, "main.rs");
    let renamed = crates.join("main.rs");
    assert!(renamed.is_file(), "main.rs was not renamed into place");
    assert!(!file.exists(), "the old name is still on disk");

    // Delete asks first, and the file is still there until confirmed.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&renamed, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(10, window, cx));
    })
    .expect("pick Delete");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 2);
    workspace.read_with(&cx, |workspace, _cx| {
        assert_eq!(
            workspace.overlays.confirm_tree_delete.as_deref(),
            Some([renamed.clone()].as_slice())
        );
    });
    assert!(
        renamed.is_file(),
        "Delete removed the file before confirmation"
    );
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.confirm_tree_deletion(cx));
    })
    .expect("confirm Delete");
    cx.run_until_parked();
    assert!(
        !renamed.exists(),
        "Delete did not remove the confirmed file"
    );

    // The tree is read again: the new folder is listed.
    render_frames(&mut cx, handle, 5);
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == "src" && row.is_dir),
            "the tree did not list the created folder"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_file_tree_row_menu_cuts_copies_pastes_and_copies_paths() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-clipboard", PROJECT_FILES);
    let crates = dir.join("crates");
    let src = dir.join("src");
    fs::create_dir_all(&crates).expect("the crates dir");
    fs::create_dir_all(&src).expect("the src dir");
    fs::write(crates.join("code.rs"), "fn main() {}\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();

    let pick = |cx: &mut HeadlessAppContext, label: &str| {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let index = workspace
                    .overlays
                    .menu
                    .as_ref()
                    .expect("a menu")
                    .items
                    .iter()
                    .position(|item| item.label.as_ref() == label)
                    .unwrap_or_else(|| panic!("no {label:?} row"));
                workspace.run_menu(index, window, cx);
            });
        })
        .expect("pick a menu row");
    };

    // Copy path writes the entry's full path to the system clipboard.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Copy path");
    let copied_path = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard");
    assert_eq!(copied_path, crates.to_string_lossy());

    // Copy puts the directory on the tree clipboard; Paste appears on a folder.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Copy");
    workspace.read_with(&cx, |workspace, _cx| {
        let clipboard = workspace
            .content
            .tree_clipboard
            .as_ref()
            .expect("clipboard");
        assert_eq!(clipboard.paths, vec![crates.clone()]);
        assert!(!clipboard.cut);
    });
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&src, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    workspace.read_with(&cx, |workspace, _cx| {
        let labels: Vec<&str> = workspace
            .overlays
            .menu
            .as_ref()
            .expect("the row menu")
            .items
            .iter()
            .map(|item| item.label.as_ref())
            .collect();
        assert_eq!(
            labels,
            [
                "New file",
                "New folder",
                "Cut",
                "Copy",
                "Paste",
                "Copy path",
                "Copy relative path",
                "Duplicate",
                "Open terminal here",
                "Reveal in file manager",
                "Rename",
                "Delete"
            ]
        );
    });
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(
        src.join("crates/code.rs").is_file(),
        "Paste did not copy the directory"
    );

    // Pasting the same copy into the same folder makes a unique name.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&src, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(
        src.join("crates copy/code.rs").is_file(),
        "the second copy reused the existing name"
    );

    // Cut dims the row and marks the clipboard; pasting moves the entry.
    let file = crates.join("code.rs");
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&file, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Cut");
    workspace.read_with(&cx, |workspace, cx| {
        let clipboard = workspace
            .content
            .tree_clipboard
            .as_ref()
            .expect("clipboard");
        assert_eq!(clipboard.paths, vec![file.clone()]);
        assert!(clipboard.cut);
        assert!(workspace.file_tree_props(cx).cut.contains(&file));
    });
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&src, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    assert!(
        !file.exists(),
        "Cut and Paste left the original file in place"
    );
    assert!(
        src.join("code.rs").is_file(),
        "Cut and Paste did not move the file"
    );
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace.content.tree_clipboard.is_none(),
            "the cut clipboard stayed after the move"
        );
    });

    // A directory cannot be pasted into itself.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Copy");
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&crates, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    pick(&mut cx, "Paste");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace
                .overlays
                .error
                .as_deref()
                .is_some_and(|message| message.contains("inside itself")),
            "pasting a folder into itself was not refused"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn renaming_and_deleting_an_open_file_keeps_its_editor_coherent() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-open-rename", PROJECT_FILES);
    let file = dir.join("open.rs");
    fs::write(&file, "fn main() {}\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&file, window, cx)
        });
    })
    .expect("open the file");
    cx.run_until_parked();

    let view = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
            tab.code_view()
        })
        .expect("the code view");
    assert_eq!(
        view.read_with(&cx, |view, _| view.path.clone()),
        Some(file.clone())
    );

    // Rename through the row menu: the editor follows the file.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&file, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let index = workspace
                .overlays
                .menu
                .as_ref()
                .expect("a menu")
                .items
                .iter()
                .position(|item| item.label.as_ref() == "Rename")
                .expect("a Rename row");
            workspace.run_menu(index, window, cx);
        });
    })
    .expect("pick Rename");
    cx.run_until_parked();
    submit_tree_name(&mut cx, handle, &workspace, "renamed.rs");
    cx.run_until_parked();
    let renamed = dir.join("renamed.rs");
    assert!(renamed.is_file(), "the file was not renamed");
    assert_eq!(
        view.read_with(&cx, |view, _| view.path.clone()),
        Some(renamed.clone()),
        "the open editor kept the old path"
    );

    // Delete it: the editor says the file is gone instead of silently forgetting.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row_menu(&renamed, point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the row menu");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let index = workspace
                .overlays
                .menu
                .as_ref()
                .expect("a menu")
                .items
                .iter()
                .position(|item| item.label.as_ref() == "Delete")
                .expect("a Delete row");
            workspace.run_menu(index, window, cx);
        });
    })
    .expect("pick Delete");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.confirm_tree_deletion(cx));
    })
    .expect("confirm Delete");
    cx.run_until_parked();
    assert!(!renamed.exists(), "the deleted file is still on disk");
    assert!(
        view.read_with(&cx, |view, _| view
            .error
            .as_deref()
            .is_some_and(|error| error.contains("deleted"))),
        "the open editor did not say the file was deleted"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_selected_rows_moves_them_and_the_open_editor_follows() {
    let dir = temp_project("voidterm-window", "tree-drop", PROJECT_FILES);
    let src = dir.join("src");
    fs::create_dir_all(&src).expect("src");
    fs::write(dir.join("a.rs"), "fn a() {}\n").expect("a");
    fs::write(dir.join("b.rs"), "fn b() {}\n").expect("b");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&dir.join("a.rs"), window, cx);
        });
    })
    .expect("open a.rs");
    cx.run_until_parked();
    workspace.update(&mut cx, |workspace, cx| {
        workspace.drop_tree_paths(&src, &[dir.join("a.rs"), dir.join("b.rs")], false, cx);
    });
    cx.run_until_parked();
    assert!(src.join("a.rs").is_file(), "a.rs did not move");
    assert!(src.join("b.rs").is_file(), "b.rs did not move");
    assert!(!dir.join("a.rs").exists(), "a.rs stayed behind");
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        let view = tab.code_view().expect("the code view");
        assert_eq!(view.read(cx).path, Some(src.join("a.rs")));
    });

    let _ = fs::remove_dir_all(&dir);
}
