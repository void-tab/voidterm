//! Path space naming: restores, duplicate suffixes, and badges.

use super::*;

#[test]
fn saved_path_spaces_come_back_with_the_project() {
    let dir = temp_project("voidterm-window", "restore-path-spaces", PROJECT_FILES);
    let kept = dir.join("kept");
    fs::create_dir_all(&kept).expect("path space root");
    let gone = dir.join("gone");
    {
        let mut project = Project::open(&dir, &dir).expect("project");
        project
            .set_path_spaces(vec![
                PathSpace {
                    name: "Kept shell".to_owned(),
                    root: kept.clone(),
                },
                PathSpace {
                    name: "Gone shell".to_owned(),
                    root: gone,
                },
            ])
            .expect("save path spaces");
    }

    let project = Project::open(&dir, &dir).expect("reopen");
    let spaces = Workspace::spaces_from_project(&project);
    assert_eq!(spaces.len(), 3, "two notes and one usable path space");
    let restored = spaces.last().expect("a restored path space");
    assert!(!restored.is_topical());
    // A name the user gave a path space survives the project reopening.
    assert_eq!(restored.name(), "Kept shell");
    assert_eq!(restored.root(), kept.as_path());
}

#[test]
fn two_path_spaces_of_one_directory_keep_their_bare_name() {
    let dir = temp_project("voidterm-window", "duplicate-path-spaces", PROJECT_FILES);
    let kept = dir.join("kept");
    fs::create_dir_all(&kept).expect("path space root");
    {
        let mut project = Project::open(&dir, &dir).expect("project");
        project
            .set_path_spaces(vec![
                PathSpace {
                    name: "kept".to_owned(),
                    root: kept.clone(),
                },
                PathSpace {
                    // A suffix left by an older run is not the row's name any more.
                    name: "kept (2)".to_owned(),
                    root: kept.clone(),
                },
            ])
            .expect("save path spaces");
    }

    let project = Project::open(&dir, &dir).expect("reopen");
    let spaces = Workspace::spaces_from_project(&project);
    let names: Vec<&str> = spaces
        .iter()
        .filter(|entry| !entry.is_topical())
        .map(|entry| entry.name())
        .collect();
    assert_eq!(
        names,
        ["kept", "kept"],
        "the list draws the numbering, not the name"
    );
}

#[test]
fn closing_one_of_two_path_spaces_leaves_the_other_bare() {
    let root =
        std::env::temp_dir().join(format!("voidterm-{}-closed-duplicate", std::process::id()));
    let root = root.join("kept");
    fs::create_dir_all(&root).expect("root");
    let mut spaces = vec![
        SpaceEntry::path(root.clone(), "kept (2)".to_owned()),
        SpaceEntry::path(root.clone(), "kept".to_owned()),
    ];
    spaces.remove(0);
    crate::workspace::spaces::normalize_path_space_names(&mut spaces);
    assert_eq!(spaces[0].name(), "kept", "the last row keeps a suffix");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn two_path_spaces_show_numbered_chips_and_closing_first_bares_the_second() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "duplicate-chips", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.create_path_space(window, cx);
            workspace.create_path_space(window, cx);
        });
    })
    .expect("create duplicate path spaces");
    cx.run_until_parked();

    let base = dir
        .file_name()
        .expect("dir name")
        .to_string_lossy()
        .into_owned();
    let dups: Vec<(usize, String, Option<u32>)> = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .space_rows(cx)
            .into_iter()
            .filter(|row| row.name == base)
            .map(|row| (row.index, row.name, row.badge))
            .collect()
    });
    assert_eq!(
        dups.len(),
        2,
        "expected two path spaces for the same directory: {dups:?}"
    );
    assert_eq!(dups[0].1, base, "the first path space kept a suffix");
    assert_eq!(dups[1].1, base, "the second path space kept a suffix");
    assert_eq!(dups[0].2, Some(1), "the first duplicate has no #1 chip");
    assert_eq!(dups[1].2, Some(2), "the second duplicate has no #2 chip");

    let first = dups[0].0;
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.delete_space(first, window, cx)
        });
    })
    .expect("close the first duplicate");
    cx.run_until_parked();

    let remaining: Vec<(String, Option<u32>)> = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .space_rows(cx)
            .into_iter()
            .filter(|row| row.name == base)
            .map(|row| (row.name, row.badge))
            .collect()
    });
    assert_eq!(
        remaining,
        vec![(base.clone(), None)],
        "closing the first duplicate left a chip or suffix: {remaining:?}"
    );
    workspace.read_with(&cx, |workspace, _| {
        let stored = workspace.project.as_ref().expect("project").path_spaces();
        let stored: Vec<_> = stored.iter().filter(|space| space.root == dir).collect();
        assert_eq!(stored.len(), 1, "the project metadata kept duplicate roots");
        assert_eq!(stored[0].name, base, "the saved name kept a suffix");
    });

    let _ = fs::remove_dir_all(&dir);
}
