//! Which pane holds the keyboard when a tab is left and returned to.

use super::*;
#[test]
fn a_tab_that_is_left_and_returned_to_keeps_its_focused_pane() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "split-focus-memory", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    // Open the terminal tab and split it downward; the split's new pane takes focus.
    let split = workspace.update(&mut cx, |workspace, cx| {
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
        cx.notify();
        index
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx);
        });
    })
    .expect("split");

    /// Which of the split tab's panes hold the keyboard.
    fn focused_panes(
        workspace: &Entity<Workspace>,
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        tab: usize,
    ) -> Vec<bool> {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.spaces.set.read(cx).get(0).expect("a space").tabs[tab]
                    .panes()
                    .iter()
                    .filter_map(|pane| match pane {
                        Pane::Terminal(terminal) => Some(terminal.read(cx).is_focused(window)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        })
        .expect("focus")
    }

    assert_eq!(
        focused_panes(&workspace, &mut cx, handle, split),
        vec![false, true],
        "the split's new pane should hold the keyboard"
    );

    // Another tab, then back to the split one.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
        });
    })
    .expect("new tab");
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.select_tab(split, window, cx);
        });
    })
    .expect("select tab");

    assert_eq!(
        focused_panes(&workspace, &mut cx, handle, split),
        vec![false, true],
        "the tab that is shown again should give the keyboard back to the pane that had it"
    );

    let _ = fs::remove_dir_all(&dir);
}
