//! The file tree: what it lists, hidden files, and non-text marks.

use super::*;

#[test]
fn the_file_tree_lists_the_focused_space_and_opens_a_file() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "file-tree", PROJECT_FILES);
    fs::create_dir_all(dir.join("crates")).expect("the crates");
    fs::write(dir.join("crates/code.rs"), "fn main() {}\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The tree starts folded, over the project's directory.
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace.content.tree.collapsed,
            "the tree did not start folded"
        );
        assert_eq!(
            workspace.content.tree.root, dir,
            "the tree is over another directory"
        );
    });

    // Unfolding it lists the directory.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(!workspace.content.tree.collapsed, "the tree did not open");
        let names: Vec<&str> = workspace
            .content
            .tree
            .rows
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert!(names.contains(&"crates"), "{names:?}");
        assert!(names.contains(&"README.md"), "{names:?}");
    });

    // A directory opens, and the tree lists what is inside it.
    let crates = dir.join("crates");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&crates, window, cx)
        });
    })
    .expect("open the directory");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        let rows = &workspace.content.tree.rows;
        let code = rows
            .iter()
            .find(|row| row.name == "code.rs")
            .expect("the file is not listed");
        assert_eq!(code.depth, 1, "the file is not under the directory");
        assert!(rows.iter().any(|row| row.name == "crates" && row.expanded));
    });

    // A file opens in a code tab of its own.
    let file = dir.join("crates/code.rs");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_row(&file, window, cx)
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(tab.is_code(), "the file did not open in a code tab");
        assert_eq!(tab.title(cx).as_ref(), "code.rs");
    });

    // The tree marks the file the active tab holds.
    workspace.read_with(&cx, |workspace, cx| {
        let props = workspace.file_tree_props(cx);
        assert_eq!(props.active.as_deref(), Some(file.as_path()));
    });

    // The project remembers how the tree was left.
    let metadata = fs::read_to_string(dir.join(".voidterm/spaces.toml")).expect("the metadata");
    assert!(
        metadata.contains("files_collapsed = false"),
        "the project did not remember the tree: {metadata:?}"
    );

    // The tree follows the focused path space.
    let scripts = dir.join("crates");
    let index = cx.update(|cx| {
        let index = workspace.read(cx).spaces.set.read(cx).len();
        workspace.update(cx, |workspace, cx| {
            workspace.spaces.set.update(cx, |spaces, _| {
                spaces.push(SpaceEntry::path(scripts.clone(), "crates".to_owned()));
            });
        });
        index
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.activate(index, window, cx));
    })
    .expect("activate the path space");
    cx.run_until_parked();
    workspace.read_with(&cx, |workspace, _cx| {
        assert_eq!(
            workspace.content.tree.root, scripts,
            "the tree did not follow the focused path space"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_tree_marks_the_files_that_are_not_text() {
    let dir = temp_project("voidterm-window", "binary-tree", PROJECT_FILES);
    let text = dir.join("notes.md");
    fs::write(&text, "# Notes\n").expect("the text file");
    let binary = dir.join("library.rlib");
    fs::write(&binary, [0x7f, 0x45, 0x4c, 0x46, 0x00, 0x02]).expect("the binary file");

    let mut tree = crate::workspace::tree::FileTree::new(false, false);
    tree.follow(dir.clone());

    let marks: HashMap<&str, bool> = tree
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.is_binary))
        .collect();
    assert_eq!(
        marks.get("notes.md"),
        Some(&false),
        "the text file is marked as binary: {marks:?}"
    );
    assert_eq!(
        marks.get("library.rlib"),
        Some(&true),
        "the binary file is not marked: {marks:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_file_tree_shows_hidden_files_when_asked() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-hidden", PROJECT_FILES);
    fs::write(dir.join(".hidden"), "secret\n").expect("the hidden file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The tree starts folded; unfolding it keeps hidden files out.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            !workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == ".hidden"),
            "a hidden file is listed"
        );
    });

    // The toggle includes them, and the project remembers.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_show_hidden(cx));
    })
    .expect("toggle hidden files");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == ".hidden"),
            "the hidden file is not listed"
        );
    });
    let metadata = fs::read_to_string(dir.join(".voidterm/spaces.toml")).expect("the metadata");
    assert!(
        metadata.contains("files_show_hidden = true"),
        "the project did not remember the hidden-file setting: {metadata:?}"
    );

    // Toggling again hides them.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_show_hidden(cx));
    })
    .expect("hide hidden files");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            !workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == ".hidden"),
            "the hidden file is still listed"
        );
    });
}

#[test]
fn the_file_tree_header_menu_toggles_hidden_files() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-header-menu", PROJECT_FILES);
    fs::write(dir.join(".hidden"), "secret\n").expect("the hidden file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Unfold the tree: hidden files stay out.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            !workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == ".hidden"),
            "a hidden file is listed before the toggle"
        );
    });

    // The tree header's menu offers including hidden files.
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_tree_menu(point(px(20.0), px(200.0)), cx);
        });
    })
    .expect("open the tree menu");
    cx.run_until_parked();

    workspace.read_with(&cx, |workspace, _cx| {
        let menu = workspace.overlays.menu.as_ref().expect("the tree menu");
        let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_ref()).collect();
        assert_eq!(
            labels,
            [
                "New file",
                "New folder",
                "Filter files",
                "Include ignored files",
                "Include hidden files"
            ],
            "the tree menu has other rows"
        );
        assert_eq!(
            menu.items[4].command.as_str(),
            "core.space.toggle-hidden-files"
        );
    });

    // Picking the row runs the toggle: hidden files join the tree.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_menu(4, window, cx));
    })
    .expect("pick the row");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    workspace.read_with(&cx, |workspace, _cx| {
        assert!(workspace.content.tree.show_hidden, "the toggle did not run");
        assert!(
            workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.name == ".hidden"),
            "the hidden file is not listed"
        );
    });
}

#[test]
fn the_tree_respects_gitignore_and_can_show_ignored_files() {
    let dir = temp_project("voidterm-window", "tree-ignore", PROJECT_FILES);
    fs::create_dir_all(dir.join("target/debug")).expect("target");
    fs::create_dir_all(dir.join("ignored")).expect("ignored");
    fs::write(dir.join(".gitignore"), "target/\nignored/\n*.log\n").expect("gitignore");
    fs::write(dir.join("target/debug/out"), "bin").expect("build output");
    fs::write(dir.join("debug.log"), "log").expect("log");
    fs::write(dir.join("ignored/secret.txt"), "secret").expect("ignored file");
    fs::write(dir.join("keep.txt"), "keep").expect("kept file");

    let mut tree = crate::workspace::tree::FileTree::new(false, true);
    tree.follow(dir.clone());
    let names: Vec<&str> = tree.rows.iter().map(|row| row.name.as_str()).collect();
    assert!(names.contains(&"keep.txt"), "{names:?}");
    assert!(
        !names.contains(&"target"),
        "ignored directory listed: {names:?}"
    );
    assert!(
        !names.contains(&"debug.log"),
        "ignored file listed: {names:?}"
    );
    assert!(
        !names.contains(&"ignored"),
        "ignored directory listed: {names:?}"
    );

    // Turning ignored files on shows them dimmed, and opens the ignored directory.
    tree = crate::workspace::tree::FileTree::new(false, true);
    tree.show_ignored = true;
    tree.expand(&dir.join("ignored"));
    tree.follow(dir.clone());
    let ignored = tree
        .rows
        .iter()
        .find(|row| row.name == "debug.log")
        .expect("ignored file is listed when asked");
    assert!(ignored.is_ignored);
    let dir_row = tree
        .rows
        .iter()
        .find(|row| row.name == "ignored")
        .expect("ignored directory is listed when asked");
    assert!(dir_row.is_ignored);
    assert!(
        tree.rows
            .iter()
            .any(|row| row.path == dir.join("ignored/secret.txt")),
        "expanded ignored directory did not list its child"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_tree_filters_to_matching_paths_and_their_parents() {
    let dir = temp_project("voidterm-window", "tree-filter", PROJECT_FILES);
    fs::create_dir_all(dir.join("src/workspace/tree")).expect("nested dirs");
    fs::write(dir.join("src/workspace/tree/actions.rs"), "fn main() {}\n").expect("match");
    fs::write(dir.join("src/other.rs"), "fn main() {}\n").expect("other");
    fs::write(dir.join("README.md"), "# readme\n").expect("readme");

    let mut tree = crate::workspace::tree::FileTree::new(false, false);
    tree.filter = "actions".to_owned();
    tree.follow(dir.clone());
    let relative: Vec<String> = tree
        .rows
        .iter()
        .map(|row| {
            row.path
                .strip_prefix(&dir)
                .expect("under root")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        relative,
        [
            "src",
            "src/workspace",
            "src/workspace/tree",
            "src/workspace/tree/actions.rs"
        ],
        "filtered rows: {relative:?}"
    );
    assert!(tree.rows[0].expanded && tree.rows[1].expanded && tree.rows[2].expanded);
    assert!(!relative.iter().any(|path| path == "src/other.rs"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_tree_selection_moves_and_extends() {
    let dir = temp_project("voidterm-window", "tree-selection", PROJECT_FILES);
    fs::create_dir_all(dir.join("a")).expect("a dir");
    fs::write(dir.join("a/one.rs"), "fn a() {}\n").expect("one");
    fs::write(dir.join("b.rs"), "fn b() {}\n").expect("b");
    fs::write(dir.join("c.rs"), "fn c() {}\n").expect("c");

    let mut tree = crate::workspace::tree::FileTree::new(false, false);
    tree.follow(dir.clone());
    let names: Vec<&str> = tree.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(&names[..3], ["a", "b.rs", "c.rs"], "rows: {names:?}");

    tree.move_cursor(1, false);
    assert_eq!(tree.cursor.as_deref(), Some(dir.join("a").as_path()));
    tree.move_cursor(1, false);
    assert_eq!(tree.cursor.as_deref(), Some(dir.join("b.rs").as_path()));
    tree.move_cursor(1, true);
    assert_eq!(tree.selected.len(), 2);
    assert!(tree.selected.contains(&dir.join("b.rs")));
    assert!(tree.selected.contains(&dir.join("c.rs")));
    tree.select_only(&dir.join("a"));
    tree.select_range(&dir.join("c.rs"));
    assert_eq!(tree.selected.len(), 3);
    tree.clear_selection();
    assert!(tree.selected.is_empty());
    tree.select_all();
    assert_eq!(tree.selected.len(), tree.rows.len());
    tree.toggle_selected(&dir.join("b.rs"));
    assert!(!tree.selected.contains(&dir.join("b.rs")));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_nested_file_reveals_it_and_the_filter_narrows_the_tree() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-reveal", PROJECT_FILES);
    let nested = dir.join("src/tree/actions.rs");
    fs::create_dir_all(dir.join("src/tree")).expect("dirs");
    fs::write(&nested, "fn main() {}\n").expect("nested");
    fs::write(dir.join("src/other.rs"), "fn other() {}\n").expect("other");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();

    // Opening a nested file from outside the tree expands its ancestors and selects it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(nested.clone(), window, cx);
        });
    })
    .expect("open the nested file");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    workspace.read_with(&cx, |workspace, _cx| {
        assert!(
            workspace
                .content
                .tree
                .rows
                .iter()
                .any(|row| row.path == nested),
            "the nested file was not revealed in the tree"
        );
        assert_eq!(
            workspace.content.tree.cursor.as_deref(),
            Some(nested.as_path())
        );
        assert!(workspace.content.tree.selected.contains(&nested));
    });

    // The filter bar narrows the tree to matching paths and their parents.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_tree_filter(window, cx));
    })
    .expect("open the filter");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let input = workspace
                .content
                .tree_filter
                .clone()
                .expect("the filter input");
            input.update(cx, |input, cx| input.set_value("other", window, cx));
            workspace.set_tree_filter("other".to_owned(), cx);
        });
    })
    .expect("type the filter");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 3);
    workspace.read_with(&cx, |workspace, _cx| {
        let names: Vec<&str> = workspace
            .content
            .tree
            .rows
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(names, ["src", "other.rs"], "filtered tree: {names:?}");
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_tree_keyboard_moves_selects_and_starts_a_rename() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-keys", PROJECT_FILES);
    fs::write(dir.join("a.txt"), "a\n").expect("a");
    fs::write(dir.join("b.txt"), "b\n").expect("b");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.focus_file_tree(window, cx));
    })
    .expect("focus the tree");
    render_frames(&mut cx, handle, 3);

    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.content.tree.cursor.clone()),
        Some(dir.join("a.txt"))
    );
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("down").expect("down"), cx);
    })
    .expect("move down");
    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.content.tree.cursor.clone()),
        Some(dir.join("b.txt"))
    );

    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-a").expect("select all"), cx);
    })
    .expect("select all");
    workspace.read_with(&cx, |workspace, _| {
        assert!(workspace.content.tree.selected.contains(&dir.join("a.txt")));
        assert_eq!(
            workspace.content.tree.selected.len(),
            workspace.content.tree.rows.len()
        );
    });

    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("f2").expect("f2"), cx);
    })
    .expect("rename");
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.overlays.tree_prompt.is_some(),
            "F2 did not open the prompt"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn switching_between_code_tabs_moves_the_tree_selection() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tree-tab-selection", PROJECT_FILES);
    let first = dir.join("a.rs");
    let second = dir.join("b.rs");
    fs::write(&first, "fn a() {}\n").expect("a");
    fs::write(&second, "fn b() {}\n").expect("b");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    for file in [&first, &second] {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_tree_row(file, window, cx);
            });
        })
        .expect("open the file");
        cx.run_until_parked();
        cx.update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                let index = workspace.active_tab_of(0, cx);
                workspace.pin_tab(index, cx);
            });
        })
        .expect("pin the tab");
        cx.run_until_parked();
    }
    render_frames(&mut cx, handle, 5);
    let tabs = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        (
            entry
                .tabs
                .iter()
                .position(|tab| tab.is_code())
                .expect("a code tab"),
            entry
                .tabs
                .iter()
                .rposition(|tab| tab.is_code())
                .expect("a code tab"),
        )
    });
    assert_ne!(tabs.0, tabs.1, "the two files did not open in two tabs");
    workspace.read_with(&cx, |workspace, _| {
        assert!(
            workspace.content.tree.selected.contains(&second),
            "opening the second file did not select it"
        );
    });

    // Switching back to the first tab selects the first file in the tree.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.select_tab(tabs.0, window, cx);
        });
    })
    .expect("select first tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(workspace.content.tree.selected.len(), 1);
        assert!(
            workspace.content.tree.selected.contains(&first),
            "switching to the first code tab did not move the tree selection"
        );
        assert_eq!(
            workspace.content.tree.cursor.as_deref(),
            Some(first.as_path()),
            "the tree cursor did not follow the selected file"
        );
        assert_eq!(
            workspace.file_tree_props(cx).active.as_deref(),
            Some(first.as_path())
        );
    });

    // And switching back to the second tab selects the second file.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.select_tab(tabs.1, window, cx);
        });
    })
    .expect("select second tab");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);
    workspace.read_with(&cx, |workspace, _| {
        assert_eq!(workspace.content.tree.selected.len(), 1);
        assert!(
            workspace.content.tree.selected.contains(&second),
            "switching to the second code tab did not move the tree selection"
        );
        assert_eq!(
            workspace.content.tree.cursor.as_deref(),
            Some(second.as_path()),
            "the tree cursor did not follow the selected file"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_tree_paints_git_state_and_rolls_it_up_to_folders() {
    if std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("no git; skipping the git tree test");
        return;
    }
    let dir = temp_project("voidterm-window", "tree-git", PROJECT_FILES);
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(dir.join("src/lib.rs"), "fn one() {}\n").expect("lib");
    fs::write(dir.join("tracked.txt"), "one\n").expect("tracked");
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "test@localhost"],
        vec!["config", "user.name", "Test"],
        vec!["add", "."],
        vec!["commit", "-qm", "initial"],
    ] {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(&args)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::write(dir.join("src/lib.rs"), "fn two() {}\n").expect("edit");
    fs::write(dir.join("untracked.txt"), "new\n").expect("untracked");

    let mut tree = crate::workspace::tree::FileTree::new(false, false);
    tree.expand(&dir.join("src"));
    tree.follow(dir.clone());
    let row = |name: &str| {
        tree.rows
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
    };
    assert_eq!(row("lib.rs").change, Some(sidebar::FileChange::Modified));
    assert_eq!(row("src").change, Some(sidebar::FileChange::Modified));
    assert_eq!(
        row("untracked.txt").change,
        Some(sidebar::FileChange::Untracked)
    );
    assert_eq!(row("tracked.txt").change, None);

    let _ = fs::remove_dir_all(&dir);
}
