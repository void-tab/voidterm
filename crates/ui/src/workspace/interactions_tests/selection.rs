//! Shift-click selection ranges over pane headers and terminal tabs.

use super::helpers::PROJECT_FILES;
use super::*;

#[test]
fn shift_clicking_split_pane_headers_shares_typed_input() {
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
        "broadcast-panes",
        PROJECT_FILES,
    );
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // A terminal tab split into two panes.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.split(Axis::Horizontal, window, cx);
        });
    })
    .expect("terminal split");
    crate::test_support::render_frames(&mut cx, handle, 30);

    let terminals = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let tab = workspace.active_tab_of(space, cx);
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        entry.tabs[tab].terminals()
    });
    assert_eq!(
        terminals.len(),
        2,
        "the tab did not split into two terminals"
    );
    let content = workspace
        .read_with(&cx, |workspace, _| {
            workspace.tabs.split_bounds.get(&Vec::new()).copied()
        })
        .expect("the split's bounds");
    let header_y = content.top().as_f32() + 17.0;
    let left_x = content.left().as_f32() + 40.0;
    let right_x = content.right().as_f32() - 40.0;

    // Focus the left pane, then Shift-click the right pane's header: both are selected
    // and their input is shared.
    cx.update_window(handle, |_, window, cx| {
        terminals[0].update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus left terminal");
    crate::test_support::shift_click(&mut cx, handle, right_x, header_y);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let (left_selected, right_selected, sharing) = workspace.read_with(&cx, |workspace, _| {
        (
            workspace.broadcast.contains(&terminals[0]),
            workspace.broadcast.contains(&terminals[1]),
            workspace.broadcast.is_sharing(),
        )
    });
    assert!(
        left_selected && right_selected,
        "Shift-clicking the second pane header did not select both panes"
    );
    assert!(sharing, "selecting two panes did not share their input");

    // Type into the left pane: the right pane receives the same keys.
    cx.update_window(handle, |_, window, cx| {
        terminals[0].update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus left terminal");
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &["e", "c", "h", "o", "space", "p", "a", "n", "e", "enter"],
    );
    let mut both = false;
    for _ in 0..150 {
        crate::test_support::render_frames(&mut cx, handle, 1);
        let texts: Vec<String> = terminals
            .iter()
            .map(|terminal| {
                terminal.read_with(&cx, |terminal, _| {
                    terminal
                        .plugin_snapshot(None)
                        .map(|snapshot| snapshot.text)
                        .unwrap_or_default()
                })
            })
            .collect();
        if texts.iter().all(|text| text.contains("pane")) {
            both = true;
            break;
        }
    }
    assert!(both, "typed input did not reach every selected pane");

    // A normal click on a pane header clears the selection.
    crate::test_support::click(&mut cx, handle, left_x, header_y);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let cleared = workspace.read_with(&cx, |workspace, _| {
        workspace.broadcast.len() == 0 && !workspace.broadcast.is_sharing()
    });
    assert!(cleared, "a normal pane click did not clear shared input");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shift_clicking_terminal_tabs_selects_a_range_and_shares_input() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "broadcast-tabs", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Two more terminal tabs in the active space.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.new_tab(window, cx);
        });
    })
    .expect("terminal tabs");
    crate::test_support::render_frames(&mut cx, handle, 20);

    let space = workspace.read_with(&cx, |workspace, _| {
        workspace.spaces.active.expect("a space")
    });
    let tab_indices: Vec<usize> = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| !tab.terminals().is_empty())
            .map(|(index, _)| index)
            .collect()
    });
    assert!(
        tab_indices.len() >= 2,
        "the active space did not get two terminal tabs"
    );
    let first = tab_indices[tab_indices.len() - 2];
    let second = tab_indices[tab_indices.len() - 1];
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.select_tab(first, window, cx));
    })
    .expect("select first tab");
    crate::test_support::render_frames(&mut cx, handle, 20);

    let tab_x = |index: usize| -> f32 {
        workspace.read_with(&cx, |workspace, _| {
            let scroll = &workspace.tabs.scroll;
            let bounds = scroll.bounds_for_item(index).expect("a tab in the strip");
            (bounds.left() + scroll.offset().x).as_f32() + 12.0
        })
    };
    let first_x = tab_x(first);
    let second_x = tab_x(second);

    // Shift-click the second terminal tab: the range covers both terminal tabs.
    crate::test_support::shift_click(&mut cx, handle, second_x, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 20);
    let (selected_tabs, sharing, active_tab) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let selected_tabs = tab_indices
            .iter()
            .filter(|index| {
                entry.tabs[**index]
                    .terminals()
                    .iter()
                    .any(|terminal| workspace.broadcast.contains(terminal))
            })
            .count();
        (
            selected_tabs,
            workspace.broadcast.is_sharing(),
            workspace.active_tab_of(space, cx),
        )
    });
    assert_eq!(
        selected_tabs, 2,
        "Shift-click did not select both terminal tabs"
    );
    assert!(sharing, "selecting two tabs did not share their input");
    assert_eq!(
        active_tab, second,
        "Shift-click did not activate the clicked tab"
    );

    // Typing in the active tab reaches the other selected tab's terminal.
    let selected_terminals = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        [
            entry.tabs[first].terminals()[0].clone(),
            entry.tabs[second].terminals()[0].clone(),
        ]
    });
    cx.update_window(handle, |_, window, cx| {
        selected_terminals[1].update(cx, |terminal, cx| {
            terminal.focus_handle(cx).focus(window, cx);
        });
    })
    .expect("focus active terminal");
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &[
            "e", "c", "h", "o", "space", "t", "a", "b", "s", "h", "a", "r", "e", "enter",
        ],
    );
    let mut both = false;
    for _ in 0..150 {
        crate::test_support::render_frames(&mut cx, handle, 1);
        let texts: Vec<String> = selected_terminals
            .iter()
            .map(|terminal| {
                terminal.read_with(&cx, |terminal, _| {
                    terminal
                        .plugin_snapshot(None)
                        .map(|snapshot| snapshot.text)
                        .unwrap_or_default()
                })
            })
            .collect();
        if texts.iter().all(|text| text.contains("tabshare")) {
            both = true;
            break;
        }
    }
    assert!(both, "selected tabs did not share typed input");

    // A normal tab click clears the selection.
    crate::test_support::click(&mut cx, handle, first_x, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let cleared = workspace.read_with(&cx, |workspace, cx| {
        workspace.broadcast.len() == 0 && workspace.active_tab_of(space, cx) == first
    });
    assert!(cleared, "a normal tab click did not clear shared input");

    let _ = fs::remove_dir_all(&dir);
}
