//! Terminal mode: the spaces belong to the app, so every window shows the same ones.

use gpui_kit::{Entity, HeadlessAppContext};

use super::Workspace;

/// The files a spaces project holds: the note, and the project's metadata.
const PROJECT_FILES: &[(&str, &str)] = &[
    ("voidterm.toml", "[project]\n"),
    ("one.md", "# One\n\nbody\n"),
];

/// The spaces the window shows, by name.
fn space_names(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .map(|entry| entry.name().to_owned())
            .collect()
    })
}

/// The terminal of the tab the window shows in its active space.
fn shown_terminal(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
) -> Option<gpui_kit::EntityId> {
    workspace.read_with(cx, |workspace, cx| {
        let space = workspace.spaces.active?;
        let entry = workspace.spaces.set.read(cx).get(space)?;
        let tab = entry.tabs.get(workspace.active_tab_of(space, cx))?;
        tab.terminals().first().map(|terminal| terminal.entity_id())
    })
}

#[test]
fn a_second_window_shows_the_spaces_of_the_first() {
    let dir = crate::test_support::temp_dir("voidterm-spaces", "shared");
    let mut cx = crate::test_support::headless_context();
    let (_handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    let names = space_names(&workspace, &cx);
    assert_eq!(names.len(), 1, "the window starts with one space");

    // A second window in terminal mode shows the same spaces: they belong to the app.
    let (second, second_workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, second, 5);

    assert_eq!(
        space_names(&second_workspace, &cx),
        names,
        "the second window does not show the spaces of the first"
    );
    assert_eq!(
        shown_terminal(&second_workspace, &cx),
        shown_terminal(&workspace, &cx),
        "the second window does not show the same terminal"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// The tab counts of every space.
fn tab_counts(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> Vec<usize> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .map(|entry| entry.tabs.len())
            .collect()
    })
}

/// The shell of one tab.
fn terminal_in(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
    space: usize,
    tab: usize,
) -> Option<gpui_kit::EntityId> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)?
            .tabs
            .get(tab)?
            .terminals()
            .first()
            .map(|terminal| terminal.entity_id())
    })
}

/// The tab the window shows in one space.
fn shown_tab(workspace: &Entity<Workspace>, cx: &HeadlessAppContext, space: usize) -> usize {
    workspace.read_with(cx, |workspace, cx| workspace.active_tab_of(space, cx))
}

#[test]
fn two_windows_of_a_project_share_their_tabs_and_terminals() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-spaces", "shared-project", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    let (second_handle, second) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, second_handle, 5);

    // Both windows show one space with the same tabs: the note, and one shell.
    assert_eq!(space_names(&second, &cx), space_names(&workspace, &cx));
    let counts = tab_counts(&workspace, &cx);
    assert_eq!(counts, vec![2], "the note and its shell");
    assert_eq!(tab_counts(&second, &cx), counts);
    assert_eq!(
        terminal_in(&second, &cx, 0, 1),
        terminal_in(&workspace, &cx, 0, 1),
        "the windows do not share the shell"
    );

    // A tab made in the first window is there in the second, with the shell it runs.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    })
    .expect("new tab");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, second_handle, 5);
    assert_eq!(tab_counts(&workspace, &cx), vec![3]);
    assert_eq!(tab_counts(&second, &cx), vec![3], "the tab did not sync");
    assert_eq!(
        terminal_in(&second, &cx, 0, 2),
        terminal_in(&workspace, &cx, 0, 2),
        "the second window does not show the new shell"
    );
    // The first window shows the tab it made; the second stays on the note.
    assert_eq!(shown_tab(&workspace, &cx, 0), 2);
    assert_eq!(shown_tab(&second, &cx, 0), 0, "the second window was moved");

    // A space made in the second window is there in the first.
    let other = dir.join("other");
    std::fs::create_dir_all(&other).expect("the other directory");
    second.update(&mut cx, |workspace, cx| {
        workspace.ensure_path_space(&other, cx)
    });
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        space_names(&workspace, &cx).len(),
        2,
        "the space did not sync"
    );
    assert_eq!(space_names(&workspace, &cx), space_names(&second, &cx));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_path_that_is_not_in_a_space_gets_one() {
    let dir = crate::test_support::temp_dir("voidterm-spaces", "path");
    let other = dir.join("other");
    std::fs::create_dir_all(&other).expect("the other directory");
    let mut cx = crate::test_support::headless_context();
    let (_handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    let index = workspace.update(&mut cx, |workspace, cx| {
        workspace.ensure_path_space(&other, cx)
    });
    assert_eq!(index, 1, "the path got a space of its own");

    // The space is there for every window: the spaces belong to the app.
    let names = space_names(&workspace, &cx);
    assert_eq!(names.len(), 2, "the space was not kept");

    // The same path again lands in the space that is already there.
    let again = workspace.update(&mut cx, |workspace, cx| {
        workspace.ensure_path_space(&other, cx)
    });
    assert_eq!(again, index, "the path got a second space");

    let _ = std::fs::remove_dir_all(&dir);
}

/// A session saved a space under a symlinked path while a launch canonicalized the same
/// directory: opening it resolves to the saved space instead of adding another row.
#[test]
fn a_terminal_session_space_at_an_alias_resolves_on_launch() {
    use std::os::unix::fs::symlink;

    let dir = crate::test_support::temp_dir("voidterm-spaces", "alias-session");
    let real = dir.join("real");
    std::fs::create_dir_all(&real).expect("real directory");
    let real = real.canonicalize().expect("canonical directory");
    let alias = dir.join("alias");
    symlink(&real, &alias).expect("alias");

    let session_path = {
        let mut cx = crate::test_support::headless_context();
        let (_handle, workspace) = crate::test_support::terminal_window(&mut cx, &real);
        cx.run_until_parked();
        let path = workspace
            .read_with(&cx, |workspace, _| workspace.session_path())
            .expect("session path");
        let file = super::session::SessionFile {
            version: super::session::SESSION_VERSION,
            root: Some(real.clone()),
            sidebar: false,
            active: Some(super::SpaceId::Path {
                root: alias.clone(),
            }),
            spaces: vec![super::session::SessionSpace {
                active: 0,
                key: super::SpaceId::Path {
                    root: alias.clone(),
                },
                name: None,
                tabs: vec![super::session::SessionTab {
                    focus: None,
                    root: super::session::SessionNode::Terminal {
                        cwd: Some(alias.clone()),
                        title: None,
                    },
                    startup: None,
                    env: Default::default(),
                    cwd: None,
                    shared: false,
                    notify_on_finish: false,
                }],
            }],
        };
        super::session::write_session(&path, &toml::to_string(&file).expect("session text"))
            .expect("write session");
        path
    };

    let mut cx = crate::test_support::headless_context();
    let (_handle, workspace) = crate::test_support::terminal_window(&mut cx, &real);
    cx.run_until_parked();
    assert_eq!(
        space_names(&workspace, &cx),
        vec!["alias".to_owned()],
        "launching at the canonical directory made a second space"
    );

    let _ = std::fs::remove_file(&session_path);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A remote space is runtime state: a session file that holds one does not reconnect the
/// host when the window comes back, and the snapshot does not write one.
#[test]
fn a_session_does_not_resume_a_remote_space() {
    use std::os::unix::fs::PermissionsExt;

    use crate::ssh::RemoteHost;

    use super::SpaceId;
    use super::session::{SessionFile, SessionNode, SessionSpace, SessionTab};

    let dir = crate::test_support::temp_dir("voidterm-spaces", "remote-session");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).expect("sub directory");
    let log = dir.join("ssh.log");
    let script = dir.join("fake-ssh.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$*\" in *\"-O exit\"*) exit 0;; esac\nexec /bin/sh\n",
            log.display()
        ),
    )
    .expect("fake ssh");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("executable");

    // A window writes its session under a name of its own; make one to learn the path.
    let session_path = {
        let mut cx = crate::test_support::headless_context();
        let (_handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
        cx.run_until_parked();
        workspace
            .read_with(&cx, |workspace, _| workspace.session_path())
            .expect("session path")
    };

    let terminal_tab = |cwd: &std::path::Path| SessionTab {
        focus: None,
        root: SessionNode::Terminal {
            cwd: Some(cwd.to_path_buf()),
            title: None,
        },
        startup: None,
        env: Default::default(),
        cwd: None,
        shared: false,
        notify_on_finish: false,
    };
    let file = SessionFile {
        version: super::session::SESSION_VERSION,
        root: Some(dir.clone()),
        sidebar: false,
        active: Some(SpaceId::Remote {
            host: "goose".to_owned(),
        }),
        spaces: vec![
            SessionSpace {
                active: 0,
                key: SpaceId::Remote {
                    host: "goose".to_owned(),
                },
                name: None,
                tabs: vec![terminal_tab(&dir)],
            },
            SessionSpace {
                active: 0,
                key: SpaceId::Path { root: sub.clone() },
                name: None,
                tabs: vec![terminal_tab(&sub)],
            },
        ],
    };
    super::session::write_session(
        &session_path,
        &toml::to_string(&file).expect("session text"),
    )
    .expect("write session");

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    // The restoring window knows the host now; an old session entry must still not use it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remotes = vec![RemoteHost::new("goose")];
            workspace.ssh_program = script.display().to_string();
            workspace.restore_session(window, cx);
        });
    })
    .expect("restore");
    cx.run_until_parked();

    let names = space_names(&workspace, &cx);
    assert!(
        names.iter().any(|name| name == "sub"),
        "the saved path space did not come back: {names:?}"
    );
    assert!(
        names.iter().all(|name| !name.starts_with("goose")),
        "a resumed session reconnected a remote space: {names:?}"
    );
    let ssh_calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        ssh_calls.is_empty(),
        "a resumed session started ssh for a remote space:\n{ssh_calls}"
    );
    let saved = workspace.read_with(&cx, |workspace, cx| workspace.session_snapshot(cx));
    assert!(
        saved
            .spaces
            .iter()
            .all(|space| { !matches!(space.key, SpaceId::Remote { .. }) }),
        "the session wrote a remote space"
    );

    let _ = std::fs::remove_file(&session_path);
    let _ = std::fs::remove_dir_all(&dir);
}
/// A space another window closed is gone: the window that still points at it acts on
/// nothing rather than panicking, and the tab it shows is never past the tabs it has.
#[test]
fn a_space_another_window_closed_is_a_no_op() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-spaces", "closed-space", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (_handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    let (second_handle, second) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, second_handle, 5);
    assert_eq!(
        tab_counts(&workspace, &cx),
        vec![2],
        "the note and its shell"
    );

    // The first window closes the space the second one is showing.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.remove_space_at(0, cx);
    });
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, second_handle, 5);
    assert!(
        tab_counts(&second, &cx).is_empty(),
        "the space is still there for the second window"
    );

    // The second window points at a tab of the space that is gone.
    second.update(&mut cx, |workspace, _cx| {
        workspace.set_active_tab(0, 99);
    });

    // Acting on the space that is gone does nothing, and does not panic.
    cx.update_window(second_handle, |_, window, cx| {
        second.update(cx, |workspace, cx| {
            workspace.activate(0, window, cx);
            workspace.select_tab(0, window, cx);
            workspace.close_tab(0, window, cx);
        });
    })
    .expect("act on the space that is gone");

    // The tab the window shows is never past the tabs the space holds.
    assert_eq!(
        shown_tab(&second, &cx, 0),
        0,
        "the window shows a tab that is not there"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
