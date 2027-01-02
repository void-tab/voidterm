//! Dragging panes and tabs between spaces, including local and remote spaces.

use super::helpers::{PROJECT_FILES, element_center, right_pane_header};
use super::*;

#[test]
fn dragging_a_pane_onto_another_space_moves_it_there() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "pane-space", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    let (source, target, terminal_tab) = workspace.read_with(&cx, |workspace, cx| {
        let source = workspace.spaces.active.expect("a space");
        let target = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find(|(index, entry)| *index != source && !entry.is_remote())
            .map(|(index, _)| index)
            .expect("another space");
        let terminal_tab = workspace
            .spaces
            .set
            .read(cx)
            .get(source)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        (source, target, terminal_tab)
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.set_active_tab(source, terminal_tab);
            workspace.split(Axis::Horizontal, window, cx);
        });
    })
    .expect("split");
    crate::test_support::render_frames(&mut cx, handle, 20);

    let (header_x, header_y) = right_pane_header(&mut cx, &workspace);
    let moved = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(source).expect("a space");
            entry
                .tabs
                .get(workspace.active_tab_of(source, cx))
                .expect("the active tab")
                .root
                .pane_at(&[1])
                .and_then(|pane| match pane {
                    Pane::Terminal(terminal) => Some(terminal),
                    _ => None,
                })
                .expect("the right terminal")
        })
        .clone();
    let target_tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(target)
            .expect("the target space")
            .tabs
            .len()
    });
    let (drop_x, drop_y) = element_center(&mut cx, handle, "space", target);

    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, header_x, header_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        header_x,
        header_y + 10.0,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.pane_space_target),
        Some(target),
        "the target space row did not report the dragged pane"
    );
    crate::test_support::mouse_up(&mut cx, handle, drop_x, drop_y);
    crate::test_support::render_frames(&mut cx, handle, 10);

    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(
            workspace.spaces.active,
            Some(source),
            "moving a pane switched the active space"
        );
        let source_entry = workspace.spaces.set.read(cx).get(source).expect("a space");
        let source_tab = &source_entry.tabs[workspace.active_tab_of(source, cx)];
        assert!(
            matches!(&source_tab.root, PaneNode::Leaf(Pane::Terminal(_))),
            "the split was not collapsed after its pane left"
        );
        assert!(
            !source_tab.terminals().contains(&moved),
            "the moved pane stayed in its source tab"
        );
        let target_entry = workspace.spaces.set.read(cx).get(target).expect("a space");
        assert_eq!(
            target_entry.tabs.len(),
            target_tabs + 1,
            "the moved pane did not become a tab in the target space"
        );
        assert!(
            target_entry
                .tabs
                .last()
                .is_some_and(|tab| tab.terminals().contains(&moved)),
            "the moved terminal is not in the target space"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_panes_between_local_and_remote_spaces_moves_them() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    use std::os::unix::fs::PermissionsExt as _;

    use crate::ssh::Remote;

    let dir = crate::test_support::temp_project(
        "voidterm-interactions",
        "pane-remote-space",
        PROJECT_FILES,
    );
    let script = dir.join("fake-ssh.sh");
    fs::write(
        &script,
        "#!/bin/sh\n\
         case \"$*\" in *\"-O exit\"*) exit 0;; esac\n\
         while [ $# -gt 0 ]; do\n\
           case \"$1\" in\n\
             -S) shift; if [ -n \"$1\" ]; then : > \"$1\"; fi ;;\n\
           esac\n\
           shift\n\
         done\n\
         exec /bin/sh\n",
    )
    .expect("fake ssh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::open_workspace_window_set_up(
        &mut cx,
        &dir,
        "/bin/sh",
        crate::test_support::WorkspaceKind::Project,
        crate::test_support::TEST_WINDOW_SIZE,
        move |workspace| {
            workspace.ssh_program = script.display().to_string();
            workspace.remotes = vec![Remote::ssh_config("pane-host")];
        },
    );
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.connect_host(0, window, cx));
    })
    .expect("connect remote host");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    let (local, remote, local_terminal_tab) = workspace.read_with(&cx, |workspace, cx| {
        let local = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find(|(_, entry)| !entry.is_remote())
            .map(|(index, _)| index)
            .expect("a local space");
        let remote = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.remote_host() == Some("pane-host"))
            .map(|(index, _)| index)
            .expect("the remote space");
        let local_terminal_tab = workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("a local space")
            .terminal_tab(None)
            .expect("a local terminal tab");
        (local, remote, local_terminal_tab)
    });

    // Move a local split pane onto the remote space's row.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.activate(local, window, cx);
            workspace.set_active_tab(local, local_terminal_tab);
            workspace.split(Axis::Horizontal, window, cx);
        });
    })
    .expect("split local terminal");
    crate::test_support::render_frames(&mut cx, handle, 20);
    let (header_x, header_y) = right_pane_header(&mut cx, &workspace);
    let local_moved = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(local).expect("a space");
            entry
                .tabs
                .get(workspace.active_tab_of(local, cx))
                .and_then(|tab| tab.root.pane_at(&[1]))
                .and_then(|pane| match pane {
                    Pane::Terminal(terminal) => Some(terminal),
                    _ => None,
                })
                .expect("the local right terminal")
        })
        .clone();
    let remote_tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(remote)
            .expect("the remote space")
            .tabs
            .len()
    });
    let (drop_x, drop_y) = element_center(&mut cx, handle, "remote-space", remote);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, header_x, header_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        header_x,
        header_y + 10.0,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.pane_space_target),
        Some(remote),
        "the remote space row did not report the dragged pane"
    );
    crate::test_support::mouse_up(&mut cx, handle, drop_x, drop_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(remote)
            .expect("the remote space");
        assert_eq!(
            entry.tabs.len(),
            remote_tabs + 1,
            "the local pane did not become a tab in the remote space"
        );
        assert!(
            entry
                .tabs
                .last()
                .is_some_and(|tab| tab.terminals().contains(&local_moved)),
            "the local pane did not land in the remote space"
        );
    });

    // Move a remote split pane out onto the local space's row.
    let remote_tab = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(remote)
            .expect("the remote space")
            .tabs
            .iter()
            .position(|tab| {
                tab.terminals()
                    .iter()
                    .any(|terminal| terminal.read(cx).is_remote())
            })
            .expect("a remote terminal tab")
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.activate(remote, window, cx);
            workspace.set_active_tab(remote, remote_tab);
            workspace.split(Axis::Horizontal, window, cx);
        });
    })
    .expect("split remote terminal");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);
    let (header_x, header_y) = right_pane_header(&mut cx, &workspace);
    let remote_moved = workspace
        .read_with(&cx, |workspace, cx| {
            let entry = workspace.spaces.set.read(cx).get(remote).expect("a space");
            entry
                .tabs
                .get(workspace.active_tab_of(remote, cx))
                .and_then(|tab| tab.root.pane_at(&[1]))
                .and_then(|pane| match pane {
                    Pane::Terminal(terminal) => Some(terminal),
                    _ => None,
                })
                .expect("the remote right terminal")
        })
        .clone();
    let local_tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("the local space")
            .tabs
            .len()
    });
    let (drop_x, drop_y) = element_center(&mut cx, handle, "space", local);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, header_x, header_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        header_x,
        header_y + 10.0,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_up(&mut cx, handle, drop_x, drop_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    workspace.read_with(&cx, |workspace, cx| {
        assert!(
            workspace.host_connected(&crate::ssh::RemoteId::ssh_config("pane-host"), cx),
            "moving one remote pane ended the remote connection"
        );
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("the local space");
        assert_eq!(
            entry.tabs.len(),
            local_tabs + 1,
            "the remote pane did not become a tab in the local space"
        );
        assert!(
            entry
                .tabs
                .last()
                .is_some_and(|tab| tab.terminals().contains(&remote_moved)),
            "the remote pane did not land in the local space"
        );
        assert!(
            remote_moved.read(cx).is_remote(),
            "the moved pane is no longer a remote terminal"
        );
    });

    // A whole tab can be dropped on the remote row as well.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.activate(local, window, cx));
    })
    .expect("activate local space");
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (local_tab, local_tab_moved, remote_tabs) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("the local space");
        let local_tab = entry
            .tabs
            .iter()
            .position(|tab| {
                tab.terminals()
                    .iter()
                    .any(|terminal| !terminal.read(cx).is_remote())
            })
            .expect("a local terminal tab");
        let moved = entry.tabs[local_tab]
            .terminals()
            .into_iter()
            .find(|terminal| !terminal.read(cx).is_remote())
            .expect("a local terminal");
        let remote_tabs = workspace
            .spaces
            .set
            .read(cx)
            .get(remote)
            .expect("the remote space")
            .tabs
            .len();
        (local_tab, moved, remote_tabs)
    });
    let local_tab_count = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("the local space")
            .tabs
            .len()
    });
    let (tab_x, tab_y) = element_center(&mut cx, handle, "tab", local_tab);
    let (drop_x, drop_y) = element_center(&mut cx, handle, "remote-space", remote);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, tab_x, tab_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        tab_x,
        tab_y + 10.0,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_up(&mut cx, handle, drop_x, drop_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    workspace.read_with(&cx, |workspace, cx| {
        let local_entry = workspace
            .spaces
            .set
            .read(cx)
            .get(local)
            .expect("the local space");
        assert_eq!(
            local_entry.tabs.len(),
            local_tab_count - 1,
            "the dragged tab stayed in the local space"
        );
        assert!(
            !local_entry
                .tabs
                .iter()
                .flat_map(super::Tab::terminals)
                .any(|terminal| terminal == local_tab_moved),
            "the dragged local terminal is still in the local space"
        );
        let remote_entry = workspace
            .spaces
            .set
            .read(cx)
            .get(remote)
            .expect("the remote space");
        assert_eq!(
            remote_entry.tabs.len(),
            remote_tabs + 1,
            "the dragged tab did not become a tab in the remote space"
        );
        assert!(
            remote_entry
                .tabs
                .last()
                .is_some_and(|tab| tab.terminals().contains(&local_tab_moved)),
            "the dragged tab is not in the remote space"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_a_tab_onto_another_space_moves_it_there() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "tab-space", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    let (source, target, terminal_tab, target_tabs, moved) =
        workspace.read_with(&cx, |workspace, cx| {
            let source = workspace.spaces.active.expect("a space");
            let target = workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .enumerate()
                .find(|(index, entry)| *index != source && !entry.is_remote())
                .map(|(index, _)| index)
                .expect("another space");
            let entry = workspace.spaces.set.read(cx).get(source).expect("a space");
            let terminal_tab = entry
                .tabs
                .iter()
                .position(|tab| !tab.terminals().is_empty())
                .expect("a terminal tab");
            let moved = entry.tabs[terminal_tab].terminals()[0].clone();
            let target_tabs = workspace
                .spaces
                .set
                .read(cx)
                .get(target)
                .expect("the target space")
                .tabs
                .len();
            (source, target, terminal_tab, target_tabs, moved)
        });
    let source_tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(source)
            .expect("the source space")
            .tabs
            .len()
    });

    let (tab_x, tab_y) = element_center(&mut cx, handle, "tab", terminal_tab);
    let (drop_x, drop_y) = element_center(&mut cx, handle, "space", target);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, tab_x, tab_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        tab_x,
        tab_y + 10.0,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, drop_x, drop_y, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.pane_space_target),
        Some(target),
        "the target space row did not report the dragged tab"
    );
    crate::test_support::mouse_up(&mut cx, handle, drop_x, drop_y);
    crate::test_support::render_frames(&mut cx, handle, 10);

    workspace.read_with(&cx, |workspace, cx| {
        assert_eq!(
            workspace.spaces.active,
            Some(source),
            "moving a tab switched the active space"
        );
        let source_entry = workspace.spaces.set.read(cx).get(source).expect("a space");
        assert_eq!(
            source_entry.tabs.len(),
            source_tabs - 1,
            "the dragged tab stayed in its source space"
        );
        assert!(
            !source_entry
                .tabs
                .iter()
                .flat_map(super::Tab::terminals)
                .any(|terminal| terminal == moved),
            "the moved terminal is still in the source space"
        );
        let target_entry = workspace.spaces.set.read(cx).get(target).expect("a space");
        assert_eq!(
            target_entry.tabs.len(),
            target_tabs + 1,
            "the dragged tab did not become a tab in the target space"
        );
        assert!(
            target_entry
                .tabs
                .last()
                .is_some_and(|tab| tab.terminals().contains(&moved)),
            "the dragged tab is not in the target space"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}
